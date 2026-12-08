use gpui_kit::Context;

use super::{Browser, SidebarView};
use crate::engine::TabId;
use crate::tabs::PanelId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Timing {
    Now,
    Leave,
    Off,
}

impl Timing {
    fn from_pref(value: &str, pointer_inside: bool) -> Self {
        match value {
            "never" => Self::Off,
            "mouseleave" if pointer_inside => Self::Leave,
            _ => Self::Now,
        }
    }
}

pub(super) struct DeferredTabVisibility {
    tab: TabId,
    switch: bool,
    scroll: bool,
}

impl DeferredTabVisibility {
    /// What waits for the pointer to leave the sidebar. A deferred panel
    /// switch also defers an immediate scroll: the tab's panel is not shown yet.
    fn plan(tab: TabId, switch: Timing, scroll: Timing) -> Option<Self> {
        let switch_on_leave = switch == Timing::Leave;
        let scroll_on_leave = scroll == Timing::Leave || (switch_on_leave && scroll == Timing::Now);
        (switch_on_leave || scroll_on_leave).then_some(Self {
            tab,
            switch: switch_on_leave,
            scroll: scroll_on_leave,
        })
    }
}

impl Browser {
    pub(super) fn update_activated_tab_visibility(&mut self, tab: TabId, cx: &mut Context<Self>) {
        self.deferred_tab_visibility = None;
        let Some(panel) = self.tree.panel(tab) else {
            return;
        };
        let pinned = self.tree.is_pinned(tab);
        if !pinned {
            self.panel_tabs.insert(panel, tab);
        }
        let (switch, scroll) = self.activation_timing(panel, pinned);
        if switch == Timing::Now {
            self.show_activated_tab_panel(panel);
        }
        if scroll == Timing::Now {
            self.scroll_to_tab(tab, cx);
        }
        self.deferred_tab_visibility = DeferredTabVisibility::plan(tab, switch, scroll);
    }

    fn activation_timing(&self, panel: PanelId, pinned: bool) -> (Timing, Timing) {
        let auxiliary = self.active_auxiliary_panel();
        if self.sidebar_view != SidebarView::Tabs && auxiliary.is_none() {
            return (Timing::Off, Timing::Off);
        }
        let locked = auxiliary.as_ref().map_or_else(
            || self.panel(self.active_panel).locked_panel,
            |panel| panel.locked_panel,
        );
        let prefs = self.prefs.borrow();
        let panel_scoped_pins = prefs.str("tabs.pinned_position") == "panel";
        let other_panel = panel != self.active_panel || auxiliary.is_some();
        let can_switch = other_panel && (!pinned || panel_scoped_pins) && !locked;
        let switch = if can_switch {
            Timing::from_pref(
                prefs.str("tabs.switch_panel_after_activation"),
                self.sidebar_pointer_inside,
            )
        } else {
            Timing::Off
        };
        let scroll = if pinned {
            Timing::Off
        } else {
            Timing::from_pref(
                prefs.str("tabs.scroll_after_activation"),
                self.sidebar_pointer_inside,
            )
        };
        (switch, scroll)
    }

    pub(super) fn show_activated_tab_panel(&mut self, panel: PanelId) {
        self.remember_panel(panel);
        self.sidebar_view = SidebarView::Tabs;
        self.active_auxiliary = None;
        self.active_panel = panel;
    }

    pub(super) fn finish_deferred_tab_visibility(&mut self, cx: &mut Context<Self>) {
        let Some(pending) = self.deferred_tab_visibility.take() else {
            return;
        };
        if pending.tab != self.active {
            return;
        }
        let Some(panel) = self.tree.panel(pending.tab) else {
            return;
        };
        let (switch, scroll) = self.activation_timing(panel, self.tree.is_pinned(pending.tab));
        if pending.switch && switch == Timing::Now {
            self.show_activated_tab_panel(panel);
        }
        if pending.scroll && scroll == Timing::Now {
            self.scroll_to_tab(pending.tab, cx);
        }
        self.session_changed(cx);
        cx.notify();
    }

    pub(super) fn update_moved_tab_visibility(&mut self, tab: TabId, cx: &mut Context<Self>) {
        let Some(panel) = self.tree.panel(tab) else {
            return;
        };
        if self.tree.is_pinned(tab) {
            return;
        }
        self.panel_tabs
            .retain(|&p, active| *active != tab || p == panel);
        self.panel_tabs.insert(panel, tab);
        let follow = self.prefs.borrow().bool("tabs.follow_active_after_move");
        if follow && self.sidebar_view == SidebarView::Tabs {
            self.show_activated_tab_panel(panel);
            self.scroll_to_tab(tab, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DeferredTabVisibility, Timing};

    #[test]
    fn a_deferred_panel_switch_also_defers_an_immediate_scroll() {
        use Timing::*;
        let plan = |switch, scroll| {
            DeferredTabVisibility::plan(7, switch, scroll).map(|plan| (plan.switch, plan.scroll))
        };
        assert_eq!(plan(Now, Now), None);
        assert_eq!(plan(Off, Off), None);
        assert_eq!(plan(Now, Leave), Some((false, true)));
        assert_eq!(plan(Leave, Now), Some((true, true)));
        assert_eq!(plan(Leave, Off), Some((true, false)));
        assert_eq!(plan(Off, Leave), Some((false, true)));
    }

    #[test]
    fn mouse_leave_policy_defers_only_while_the_pointer_is_in_the_sidebar() {
        assert_eq!(Timing::from_pref("always", true), Timing::Now);
        assert_eq!(Timing::from_pref("never", false), Timing::Off);
        assert_eq!(Timing::from_pref("mouseleave", true), Timing::Leave);
        assert_eq!(Timing::from_pref("mouseleave", false), Timing::Now);
    }
}
