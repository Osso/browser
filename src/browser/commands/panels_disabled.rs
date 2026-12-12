//! Panels-off stub for `commands::panels`: with one flat tab list there is
//! no panel navigation. The target type stays so search/selection code
//! that names it keeps compiling; every operation is a no-op.

use gpui_kit::*;

use super::super::sidebar_search::Destination;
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
            Self::Auxiliary(_, AuxiliaryPanelKind::Bookmarks) => Destination::Bookmarks,
            Self::Auxiliary(_, AuxiliaryPanelKind::History) => Destination::History,
        }
    }
}

impl Browser {
    pub(in crate::browser) fn current_panel_target(&self) -> PanelShortcutTarget {
        self.shown_panel_target()
    }

    pub(in crate::browser) fn shown_panel_target(&self) -> PanelShortcutTarget {
        PanelShortcutTarget::View(self.current_destination())
    }

    pub(in crate::browser) fn activate_panel_target(
        &mut self,
        target: PanelShortcutTarget,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
        match target {
            PanelShortcutTarget::View(Destination::Tabs(_)) => {}
            PanelShortcutTarget::View(view) => {
                let _ = view;
            }
            PanelShortcutTarget::Auxiliary(_, _) => {}
        }
    }

    pub(in crate::browser) fn step_panel(
        &mut self,
        _direction: Direction,
        _shown_only: bool,
        _cyclic: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    pub(super) fn navigation_panel_target(&self) -> PanelShortcutTarget {
        self.current_panel_target()
    }

    pub(super) fn loop_panels(
        &mut self,
        _direction: Direction,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    pub(in crate::browser) fn scroll_panel(&self, _direction: Direction, _cx: &mut Context<Self>) {}

    pub(in crate::browser) fn shown_tab_list(&self) -> &ListState {
        &self.commands.scroll
    }

    pub(super) fn open_bookmarks_shortcut(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    pub(super) fn hide_selected_panel(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}

    pub(super) fn open_panel_config(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}
}
