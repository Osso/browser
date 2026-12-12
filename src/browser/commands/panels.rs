use super::*;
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

impl Browser {
    pub(in crate::browser) fn current_panel_target(&self) -> PanelShortcutTarget {
        if let Some(preview) = self.sidebar_search.preview {
            return preview;
        }
        self.shown_panel_target()
    }

    pub(in crate::browser) fn shown_panel_target(&self) -> PanelShortcutTarget {
        let shown = self.current_destination();
        let Some(panel) = self.active_auxiliary_panel() else {
            return PanelShortcutTarget::View(shown);
        };
        let target = PanelShortcutTarget::Auxiliary(panel.id, panel.kind);
        if target.destination() == shown {
            target
        } else {
            PanelShortcutTarget::View(shown)
        }
    }

    pub(in crate::browser) fn activate_panel_target(
        &mut self,
        target: PanelShortcutTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            PanelShortcutTarget::View(view) => self.activate_destination(view, window, cx),
            PanelShortcutTarget::Auxiliary(id, _) => self.select_auxiliary_panel(id, window, cx),
        }
    }

    pub(in crate::browser) fn step_panel(
        &mut self,
        direction: Direction,
        shown_only: bool,
        cyclic: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.navigation_panel_target();
        let panels = self.cycling_panels(shown_only, current);
        if let Some(next) = adjacent_destination(&panels, current, direction, cyclic) {
            self.reset_sidebar_selection(cx);
            self.reveal_nav_target(next);
            self.activate_panel_target(next, window, cx);
        }
    }

    pub(super) fn navigation_panel_target(&self) -> PanelShortcutTarget {
        match self.current_panel_target() {
            #[cfg(feature = "bookmarks")]
            PanelShortcutTarget::View(Destination::Bookmarks | Destination::History) => {
                PanelShortcutTarget::View(Destination::Tabs(self.active_panel))
            }
            #[cfg(not(feature = "bookmarks"))]
            PanelShortcutTarget::View(Destination::History) => {
                PanelShortcutTarget::View(Destination::Tabs(self.active_panel))
            }
            panel => panel,
        }
    }

    fn cycling_panels(
        &self,
        shown_only: bool,
        current: PanelShortcutTarget,
    ) -> Vec<PanelShortcutTarget> {
        let skip_empty = self.prefs.borrow().bool("sidebar.skip_empty_panels");
        self.ordered_nav_targets()
            .into_iter()
            .filter(|&(target, hidden)| {
                let eligible = !self.skip_panel_on_switch(target, skip_empty);
                target == current || (eligible && (!shown_only || hidden.is_none()))
            })
            .map(|(target, _)| target)
            .collect()
    }

    fn skip_panel_on_switch(&self, target: PanelShortcutTarget, skip_empty: bool) -> bool {
        match target {
            PanelShortcutTarget::View(Destination::Tabs(panel)) => {
                self.panel(panel).skip_on_switching || (skip_empty && self.tree.count(panel) == 0)
            }
            PanelShortcutTarget::Auxiliary(id, _) => self
                .auxiliary_panel(id)
                .is_some_and(|panel| panel.skip_on_switching),
            _ => false,
        }
    }

    pub(super) fn loop_panels(
        &mut self,
        direction: Direction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let shown_only = self
            .prefs
            .borrow()
            .bool("keybindings.loopPanelsIgnoreHidden");
        self.step_panel(direction, shown_only, true, window, cx);
    }

    pub(in crate::browser) fn scroll_panel(&self, direction: Direction, cx: &mut Context<Self>) {
        match self.sidebar_destination() {
            Destination::Tabs(_) => self.scroll_tab_list(direction),
            #[cfg(feature = "bookmarks")]
            Destination::Bookmarks => self.scroll_bookmarks(direction),
            #[cfg(feature = "history")]
            Destination::History => self.history_panel.update(cx, |history, cx| {
                history.scroll_to_edge(direction, cx);
            }),
            #[cfg(not(feature = "history"))]
            Destination::History => {}
        }
        cx.notify();
    }

    pub(in crate::browser) fn shown_tab_list(&self) -> &ListState {
        if self.sidebar_search.needle().is_some() {
            &self.sidebar_search.tab_list
        } else {
            &self.commands.scroll
        }
    }

    fn scroll_tab_list(&self, direction: Direction) {
        let list = self.shown_tab_list();
        match direction {
            Direction::Previous => list.scroll_to(ListOffset::default()),
            Direction::Next => list.scroll_to_end(),
        }
    }

    #[cfg(feature = "bookmarks")]
    fn scroll_bookmarks(&self, direction: Direction) {
        let scroll = self.bookmark_scroll_handle();
        let y = match direction {
            Direction::Previous => px(0.),
            Direction::Next => -scroll.max_offset().y,
        };
        scroll.set_offset(point(px(0.), y));
    }

    #[cfg(feature = "bookmarks")]
    pub(super) fn open_bookmarks_shortcut(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let PanelShortcutTarget::View(Destination::Tabs(_) | Destination::Bookmarks) =
            self.current_panel_target()
        {
            self.open_bookmarks_subpanel(window, cx);
        }
    }

    pub(super) fn hide_selected_panel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self.current_panel_target();
        let target = self.selected_destination().unwrap_or(shown);
        self.reset_sidebar_selection(cx);
        match target {
            PanelShortcutTarget::View(Destination::Tabs(panel)) => {
                self.hide_tab_panel(panel, window, cx)
            }
            PanelShortcutTarget::Auxiliary(panel, _) => {
                self.set_auxiliary_panel_hidden(panel, true, cx);
                if target == shown {
                    self.select_panel(self.active_panel, window, cx);
                }
            }
            PanelShortcutTarget::View(_) => {}
        }
    }

    pub(super) fn open_panel_config(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let target = self
            .selected_destination()
            .unwrap_or_else(|| self.current_panel_target());
        self.reset_sidebar_selection(cx);
        match target {
            PanelShortcutTarget::View(Destination::Tabs(panel)) => {
                self.edit_panel_popup(panel, window, cx)
            }
            PanelShortcutTarget::Auxiliary(panel, _) => {
                self.edit_auxiliary_panel_popup(panel, window, cx)
            }
            PanelShortcutTarget::View(_) => {}
        }
    }
}
