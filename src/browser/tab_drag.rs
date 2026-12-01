use std::time::Duration;

use super::*;
use sidebar::DraggedTab;

const NAV_HOVER_DELAY: Duration = Duration::from_millis(750);
const HIDDEN_NAV_HOVER_DELAY: Duration = Duration::from_millis(250);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum HoverTarget {
    Tab { id: TabId, pointer: bool },
    Panel(PanelId),
    HiddenPanels,
}

pub(super) struct DragHover {
    target: HoverTarget,
    bounds: Bounds<Pixels>,
    modifiers: Modifiers,
    tasks: Vec<Task<()>>,
}

#[derive(Clone, Copy)]
enum HoverEffect {
    Activate(TabId),
    ToggleBranch(TabId),
    SwitchPanel(PanelId),
    ShowHiddenPanels,
}

impl Browser {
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
        let unchanged = self
            .drag_hover
            .as_ref()
            .is_some_and(|hover| hover.target == target && hover.modifiers == modifiers);
        if unchanged {
            if let Some(hover) = &mut self.drag_hover {
                hover.bounds = bounds;
            }
            return;
        }
        let effects = self.drag_hover_effects(target, modifiers);
        let tasks = effects
            .into_iter()
            .map(|(effect, delay)| schedule_hover(effect, delay, window, cx))
            .collect();
        self.drag_hover = Some(DragHover {
            target,
            bounds,
            modifiers,
            tasks,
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

    fn drag_hover_effects(
        &self,
        target: HoverTarget,
        modifiers: Modifiers,
    ) -> Vec<(HoverEffect, Duration)> {
        match target {
            HoverTarget::Panel(panel)
                if panel != self.active_panel || self.sidebar_view != SidebarView::Tabs =>
            {
                vec![(HoverEffect::SwitchPanel(panel), NAV_HOVER_DELAY)]
            }
            HoverTarget::HiddenPanels if !self.hidden_panels_open => {
                vec![(HoverEffect::ShowHiddenPanels, HIDDEN_NAV_HOVER_DELAY)]
            }
            HoverTarget::Tab { id, pointer } => self.row_hover_effects(id, pointer, modifiers),
            _ => Vec::new(),
        }
    }

    fn row_hover_effects(
        &self,
        id: TabId,
        pointer: bool,
        modifiers: Modifiers,
    ) -> Vec<(HoverEffect, Duration)> {
        let prefs = self.prefs.borrow();
        let expand_mode = prefs.str("tabs.dnd_expand");
        let on_pointer = expand_mode == "pointer" && pointer;
        let can_activate = prefs.bool("tabs.dnd_activate") && !on_pointer;
        let can_expand = self.tree.is_parent(id) && (on_pointer || expand_mode == "hover");
        let activate = can_activate.then(|| {
            (
                HoverEffect::Activate(id),
                hover_delay(
                    &prefs,
                    modifiers,
                    "tabs.dnd_activate_delay",
                    "tabs.dnd_activate_modifier",
                ),
            )
        });
        let expand = can_expand.then(|| {
            (
                HoverEffect::ToggleBranch(id),
                hover_delay(
                    &prefs,
                    modifiers,
                    "tabs.dnd_expand_delay",
                    "tabs.dnd_expand_modifier",
                ),
            )
        });
        activate.into_iter().chain(expand).collect()
    }

    fn apply_drag_hover(
        &mut self,
        effect: HoverEffect,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(hover) = self.drag_hover.as_ref() else {
            return;
        };
        if !cx.has_active_drag() || !hover.bounds.contains(&window.mouse_position()) {
            return;
        }
        match effect {
            HoverEffect::Activate(id) if self.tabs.contains_key(&id) => {
                self.select_tab(id, window, cx)
            }
            HoverEffect::ToggleBranch(id) if self.tree.is_parent(id) => self.toggle_fold(id, cx),
            HoverEffect::SwitchPanel(panel) => self.select_panel(panel, window, cx),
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
    use super::hover_delay;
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
        let activate = |mods| {
            hover_delay(
                &prefs,
                mods,
                "tabs.dnd_activate_delay",
                "tabs.dnd_activate_modifier",
            )
        };
        assert_eq!(activate(Modifiers::default()), Duration::from_millis(1200));
        assert_eq!(activate(ctrl), Duration::ZERO);
        assert_eq!(
            hover_delay(
                &prefs,
                ctrl,
                "tabs.dnd_expand_delay",
                "tabs.dnd_expand_modifier"
            ),
            Duration::from_millis(750)
        );
    }
}
