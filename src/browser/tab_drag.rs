use std::time::{Duration, Instant};

use super::*;
use sidebar::DraggedTab;
use window_drag::WindowPayload;

const NAV_HOVER_DELAY: Duration = Duration::from_millis(750);
const HIDDEN_NAV_HOVER_DELAY: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HoverTarget {
    Tab { id: TabId, pointer: bool },
    Panel(PanelId),
    HiddenPanels,
    Bookmarks(Option<PanelId>),
}

pub(super) struct DragHover {
    target: HoverTarget,
    bounds: Bounds<Pixels>,
    modifiers: Modifiers,
    tasks: Vec<Task<()>>,
    completed: Vec<HoverEffect>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum HoverEffect {
    Activate(TabId),
    ToggleBranch(TabId),
    SwitchPanel(PanelId),
    ShowHiddenPanels,
    OpenBookmarks(Option<PanelId>),
}

impl HoverEffect {
    fn delay(self, prefs: &Prefs, modifiers: Modifiers) -> Duration {
        let (delay, modifier) = match self {
            Self::Activate(_) => ("tabs.dnd_activate_delay", "tabs.dnd_activate_modifier"),
            Self::ToggleBranch(_) => ("tabs.dnd_expand_delay", "tabs.dnd_expand_modifier"),
            Self::SwitchPanel(_) | Self::OpenBookmarks(_) => return NAV_HOVER_DELAY,
            Self::ShowHiddenPanels => return HIDDEN_NAV_HOVER_DELAY,
        };
        hover_delay(prefs, modifiers, delay, modifier)
    }
}

pub(super) struct TabDrag {
    payload: DraggedTab,
    started: Instant,
}

pub(super) fn capture_drag_release(cx: &mut Context<Browser>) -> impl IntoElement {
    let dispatch = cx.listener(Browser::release_sidebar_drag);
    canvas(
        |_, _, _| (),
        move |_, _, window, _| {
            // The native page surface blocks hit-testing in the ordinary drop listener.
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    dispatch(event, window, cx);
                }
            });
        },
    )
    .absolute()
}

impl Browser {
    pub(super) fn begin_tab_drag(&mut self, payload: &DraggedTab) {
        self.tab_drag = Some(TabDrag {
            payload: payload.clone(),
            started: Instant::now(),
        });
    }

    fn release_sidebar_drag(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button != MouseButton::Left || !cx.has_active_drag() {
            return;
        }
        let bounds = Bounds::new(Point::default(), window.viewport_size());
        if !bounds.contains(&event.position) {
            self.release_outside_window(window, cx);
            return;
        }
        if event.position.x >= style::scaled_px(style::SIDEBAR_WIDTH) {
            self.release_over_page(window, cx);
        }
    }

    fn release_outside_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let payload = self.tab_drag.take().map(|drag| WindowPayload::Tabs {
            ids: self.drag_tab_ids(&drag),
            tear_off: self.can_tear_off(&drag),
        });
        let payload = payload.or_else(|| self.bookmark_drag.take().map(WindowPayload::Bookmarks));
        if let Some(payload) = payload {
            cx.stop_active_drag(window);
            cx.stop_propagation();
            window_drag::queue_release(self, payload, cx);
        }
    }

    fn release_over_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(drag) = self.tab_drag.take() else {
            return;
        };
        if self.can_tear_off(&drag) {
            cx.stop_active_drag(window);
            cx.stop_propagation();
            let ids = self.drag_tab_ids(&drag);
            self.move_tabs_to_new_window(&ids, window, cx);
        }
    }

    fn drag_tab_ids(&self, drag: &TabDrag) -> Vec<TabId> {
        drag.payload
            .roots()
            .iter()
            .flat_map(|&id| self.tree.branch(id))
            .collect()
    }

    fn can_tear_off(&self, drag: &TabDrag) -> bool {
        let prefs = self.prefs.borrow();
        let timeout = Duration::from_millis(prefs.int("tabs.dnd_outside_delay") as u64);
        prefs.str("tabs.dnd_outside") == "win" && drag.started.elapsed() >= timeout
    }

    pub(super) fn track_tab_drag(
        &mut self,
        event: &DragMoveEvent<DraggedTab>,
        cx: &mut Context<Self>,
    ) {
        let outside_hover = self
            .drag_hover
            .as_ref()
            .is_some_and(|hover| !hover.bounds.contains(&event.event.position));
        if outside_hover {
            self.drag_hover = None;
        }
        if event.event.position.x >= style::scaled_px(style::SIDEBAR_WIDTH) {
            self.set_drop_marker(None, cx);
        }
    }

    pub(super) fn update_drag_hover(
        &mut self,
        target: HoverTarget,
        bounds: Bounds<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let modifiers = window.modifiers();
        let mut completed = Vec::new();
        if let Some(hover) = self
            .drag_hover
            .as_mut()
            .filter(|hover| hover.target == target)
        {
            hover.bounds = bounds;
            if hover.modifiers == modifiers {
                return;
            }
            completed = std::mem::take(&mut hover.completed);
        }
        let prefs = self.prefs.borrow();
        let tasks = self
            .drag_hover_effects(target, &prefs)
            .into_iter()
            .filter(|effect| !completed.contains(effect))
            .map(|effect| schedule_hover(effect, effect.delay(&prefs, modifiers), window, cx))
            .collect();
        self.drag_hover = Some(DragHover {
            target,
            bounds,
            modifiers,
            tasks,
            completed,
        });
    }

    pub(super) fn update_drag_modifiers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !cx.has_active_drag() {
            return;
        }
        if let Some(hover) = &self.drag_hover {
            self.update_drag_hover(hover.target, hover.bounds, window, cx);
        }
    }

    fn drag_hover_effects(&self, target: HoverTarget, prefs: &Prefs) -> Vec<HoverEffect> {
        match target {
            HoverTarget::Panel(panel)
                if panel != self.active_panel || self.sidebar_view != SidebarView::Tabs =>
            {
                vec![HoverEffect::SwitchPanel(panel)]
            }
            HoverTarget::HiddenPanels if !self.hidden_panels_open => {
                vec![HoverEffect::ShowHiddenPanels]
            }
            HoverTarget::Tab { id, pointer } => self.row_hover_effects(id, pointer, prefs),
            HoverTarget::Bookmarks(panel) => {
                let unchanged =
                    self.sidebar_view == SidebarView::Bookmarks && self.active_auxiliary == panel;
                (!unchanged)
                    .then_some(HoverEffect::OpenBookmarks(panel))
                    .into_iter()
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    fn row_hover_effects(&self, id: TabId, pointer: bool, prefs: &Prefs) -> Vec<HoverEffect> {
        let expand_mode = prefs.str("tabs.dnd_expand");
        let on_pointer = expand_mode == "pointer" && pointer;
        let can_activate = prefs.bool("tabs.dnd_activate") && !on_pointer;
        let can_expand = self.tree.is_parent(id) && (on_pointer || expand_mode == "hover");
        let activate = can_activate.then_some(HoverEffect::Activate(id));
        let expand = can_expand.then_some(HoverEffect::ToggleBranch(id));
        activate.into_iter().chain(expand).collect()
    }

    fn apply_drag_hover(
        &mut self,
        effect: HoverEffect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(hover) = self.drag_hover.as_mut() else {
            return;
        };
        if !cx.has_active_drag() || !hover.bounds.contains(&window.mouse_position()) {
            return;
        }
        hover.completed.push(effect);
        match effect {
            HoverEffect::Activate(id) if self.tabs.contains_key(&id) => {
                self.select_tab(id, window, cx)
            }
            HoverEffect::ToggleBranch(id) if self.tree.is_parent(id) => self.toggle_fold(id, cx),
            HoverEffect::SwitchPanel(panel) => self.select_panel(panel, window, cx),
            HoverEffect::OpenBookmarks(Some(panel)) => {
                self.select_auxiliary_panel(panel, window, cx)
            }
            HoverEffect::OpenBookmarks(None) => self.select_bookmarks_launcher(window, cx),
            HoverEffect::ShowHiddenPanels => {
                self.hidden_panels_open = true;
                cx.notify();
            }
            _ => {}
        }
    }

    pub(super) fn clear_drag_hover(&mut self) {
        if let Some(mut hover) = self.drag_hover.take() {
            hover.tasks.clear();
        }
    }
}

fn schedule_hover(
    effect: HoverEffect,
    delay: Duration,
    window: &mut Window,
    cx: &mut Context<Browser>,
) -> Task<()> {
    cx.spawn_in(window, async move |this, cx| {
        cx.background_executor().timer(delay).await;
        let _ = this.update_in(cx, |browser, window, cx| {
            browser.apply_drag_hover(effect, window, cx)
        });
    })
}

fn hover_delay(
    prefs: &Prefs,
    modifiers: Modifiers,
    delay_key: &str,
    modifier_key: &str,
) -> Duration {
    let skip_delay = match prefs.str(modifier_key) {
        "alt" => modifiers.alt,
        "shift" => modifiers.shift,
        "ctrl" => modifiers.control,
        _ => false,
    };
    if skip_delay {
        return Duration::ZERO;
    }
    Duration::from_millis(prefs.int(delay_key) as u64)
}

#[cfg(test)]
mod tests {
    use super::HoverEffect;
    use crate::prefs::{PrefValue, Prefs};
    use gpui_kit::Modifiers;
    use std::time::Duration;

    #[test]
    fn a_configured_modifier_skips_only_its_own_drag_delay() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        prefs
            .set("tabs.dnd_activate_delay", PrefValue::Int(1200))
            .unwrap();
        prefs
            .set("tabs.dnd_activate_modifier", PrefValue::Str("ctrl".into()))
            .unwrap();
        let ctrl = Modifiers {
            control: true,
            ..Modifiers::default()
        };
        let activate = HoverEffect::Activate(1);
        let expand = HoverEffect::ToggleBranch(1);
        assert_eq!(
            activate.delay(&prefs, Modifiers::default()),
            Duration::from_millis(1200)
        );
        assert_eq!(activate.delay(&prefs, ctrl), Duration::ZERO);
        assert_eq!(expand.delay(&prefs, ctrl), Duration::from_millis(750));
    }
}
