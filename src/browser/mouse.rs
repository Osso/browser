//! Sidebar pointer gestures. Scroll policy and click state are independent of the renderer.

use std::time::{Duration, Instant};

use gpui_kit::*;

use super::Browser;
#[cfg(feature = "panels")]
use super::sidebar_search::Destination;
use super::style::scaled_px;
use super::tab_menu::{Action, Target};
use crate::engine::{Command, TabId};
#[cfg(feature = "panels")]
use crate::panel_layout::NewTabButton;
use crate::prefs::Prefs;
#[cfg(feature = "panels")]
use crate::tabs::Direction;
#[cfg(any(feature = "panels", feature = "bookmarks"))]
use crate::tabs::PanelId;
use crate::tabs::Placement;

mod selection;
mod wheel;

#[cfg(feature = "panels")]
use wheel::PanelWheel;
use wheel::WheelAxis;
pub(super) use wheel::WheelZone;

const HOLD_SLOP: f32 = 6.;

#[derive(Default)]
pub(super) struct SidebarMouse {
    horizontal: WheelAxis,
    vertical: WheelAxis,
    #[cfg(feature = "panels")]
    panel_wheel: PanelWheel,
    pub(super) preselected: Option<TabId>,
    tab_cycle_paused_until: Option<Instant>,
    hold: Option<Hold>,
    range: Option<CloseRange>,
    right_sweep: Option<RightSweep>,
}

struct RightSweep {
    start: TabId,
    press_y: Pixels,
    swept: bool,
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
    before: Vec<TabId>,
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
            cx.listener(|this, event, _, cx| {
                this.release_tab_hold(event, cx);
                this.mouse.right_sweep = None;
            }),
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
                    this.close_tab_from_pointer(id, window, cx);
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
                this.close_tab_from_pointer(id, window, cx);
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
            if event.button == MouseButton::Right && !self.selection.contains(tab) {
                self.mouse.right_sweep = Some(RightSweep {
                    start: tab,
                    press_y: event.position.y,
                    swept: false,
                });
            }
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
            self.select_modified_tab(tab, event.modifiers(), cx);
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

    pub(super) fn activate_clicked_tab(
        &mut self,
        tab: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.mouse.preselected = None;
        self.clear_panel_selection();
        if !self.tab_selection_reset_locked() {
            self.commands.selection_anchor = None;
        }
        let prefs = self.prefs.borrow();
        let flip = tab == self.active && prefs.bool("mouse.tabsSecondClickActPrev");
        drop(prefs);
        if flip {
            self.flip_tab(window, cx);
        } else {
            self.click_tab(tab, Modifiers::none(), window, cx);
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
            "close" => self.close_tab_from_pointer(tab, window, cx),
            "reload" => self.apply_tab_action(Action::Reload, &[tab], window, cx),
            "discard_or_close" if self.is_unloaded(tab) => {
                self.close_tab_from_pointer(tab, window, cx)
            }
            "discard" | "discard_or_close" => self.unload_tabs(&[tab], window, cx),
            "duplicate" => self.duplicate_tab(tab, false, window, cx),
            "edit_title" => self.apply_tab_action(Action::EditTitle, &[tab], window, cx),
            "unpin" => self.apply_tab_action(Action::Pin(false), &[tab], window, cx),
            "dup_child" => self.duplicate_tab(tab, true, window, cx),
            "pin" => self.toggle_pin(tab, cx),
            "mute" => self.toggle_mute(tab, cx),
            "clear_cookies" => self.engine.send(Command::ClearSiteCookies(tab)),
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
            #[cfg(feature = "panels")]
            "prev" => self.step_panel(Direction::Previous, false, false, window, cx),
            #[cfg(feature = "panels")]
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
            #[cfg(feature = "panels")]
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

    #[cfg(feature = "panels")]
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

    #[cfg(feature = "panels")]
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
                self.close_tabs_without_children(&self.tree.panel_tab_ids(panel, false), window, cx)
            }
            "rm_rmp" => {
                self.close_panel_duplicates(&self.tree.panel_tab_ids(panel, false), window, cx)
            }
            "discard" => self.unload_tabs(&self.tree.panel_tab_ids(panel, true), window, cx),
            #[cfg(feature = "bookmarks")]
            "bookmark" | "bkm_rmp" => {
                self.bookmark_panel_tabs(panel, action == "bkm_rmp", window, cx)
            }
            "hide" => self.hide_tab_panel(panel, window, cx),
            _ => {}
        }
    }

    #[cfg(feature = "bookmarks")]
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
            self.close_tabs_without_children(&ids, window, cx);
        }
    }

    #[cfg(feature = "panels")]
    pub(super) fn new_tab_button_middle(
        &mut self,
        home: Option<&str>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let reopen = self.prefs.borrow().str("mouse.newTabMiddleClickAction") == "reopen";
        if reopen {
            let panel = self.active_panel;
            let shortcut = NewTabButton {
                url: home.map(str::to_owned),
                container: Some(self.panel_default_container(panel).unwrap_or_default()),
            };
            self.apply_new_tab_shortcut(panel, &shortcut, window, cx);
        } else {
            self.open_plus_child(home, window, cx);
        }
    }

    #[cfg(feature = "panels")]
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
            self.open_new_tab_button(home.map(str::to_owned), window, cx);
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

#[cfg(test)]
mod tests {
    use gpui_kit::Modifiers;

    use super::{PanelClick, middle_action, plain_click};
    use crate::prefs::{PrefValue, Prefs};

    #[test]
    fn each_empty_panel_click_reads_its_own_action_and_tab_position() {
        let directory = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
        for (name, value) in [
            ("mouse.tabsPanelLeftClickAction", "prev"),
            ("mouse.tabsPanelLeftClickTabPos", "btn"),
            ("mouse.tabsPanelDoubleClickAction", "collapse"),
            ("mouse.tabsPanelDoubleClickTabPos", "start"),
            ("mouse.tabsPanelMiddleClickAction", "rm_act_tab"),
            ("mouse.tabsPanelMiddleClickTabPos", "end"),
            ("mouse.tabsPanelRightClickAction", "next"),
        ] {
            prefs.set(name, PrefValue::Str(value.into())).unwrap();
        }
        let read = |click: PanelClick| {
            let (action, position) = click.prefs();
            (prefs.str(action), position.map(|name| prefs.str(name)))
        };
        assert_eq!(read(PanelClick::Left), ("prev", Some("btn")));
        assert_eq!(read(PanelClick::Double), ("collapse", Some("start")));
        assert_eq!(read(PanelClick::Middle), ("rm_act_tab", Some("end")));
        assert_eq!(read(PanelClick::Right), ("next", None));
    }

    #[test]
    fn only_clicks_without_ctrl_or_shift_are_plain() {
        let with = |control, shift| {
            plain_click(Modifiers {
                control,
                shift,
                ..Modifiers::default()
            })
        };
        assert!(with(false, false));
        assert!(!with(true, false));
        assert!(!with(false, true));
        assert!(!with(true, true));
    }

    #[test]
    fn middle_click_modifiers_win_unless_set_to_none_and_pins_use_their_own_action() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        let ctrl = Modifiers {
            control: true,
            ..Modifiers::default()
        };
        let both = Modifiers {
            shift: true,
            ..ctrl
        };
        let plain = Modifiers::default();
        assert_eq!(middle_action(&prefs, plain, false), "close");
        assert_eq!(middle_action(&prefs, plain, true), "discard");
        assert_eq!(middle_action(&prefs, both, true), "discard");
        prefs
            .set("mouse.tabMiddleClickCtrl", PrefValue::Str("none".into()))
            .unwrap();
        assert_eq!(middle_action(&prefs, both, false), "duplicate");
        assert_eq!(middle_action(&prefs, ctrl, false), "close");
        prefs
            .set("mouse.tabMiddleClickShift", PrefValue::Str("none".into()))
            .unwrap();
        assert_eq!(middle_action(&prefs, both, true), "discard");
    }
}
