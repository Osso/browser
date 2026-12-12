//! Panels-off stub for `panel_nav`: the agent build has no nav bar.

use gpui_kit::*;

use super::Browser;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum NavMode {
    Inline,
    Wrap,
    Left,
    Right,
    Hidden,
}

impl NavMode {
    pub(super) fn is_horizontal(self) -> bool {
        matches!(self, Self::Inline | Self::Wrap)
    }
}

#[derive(Default)]
pub(super) struct NavPopups {
    pub(super) recent_open: bool,
    pub(super) recent_bottom: bool,
    pub(super) history_open: bool,
}

impl Browser {
    pub(super) fn nav_mode(&self) -> NavMode {
        NavMode::Hidden
    }

    pub(super) fn render_sidebar_nav(
        &self,
        _window: &Window,
        _cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div().id("panel-nav-disabled")
    }

    pub(super) fn render_bottom_subpanel_bar(&self, _cx: &mut Context<Self>) -> Option<Div> {
        None
    }

    pub(super) fn render_recent_nav_popup(&self, _cx: &mut Context<Self>) -> Option<AnyElement> {
        None
    }

    pub(super) fn render_history_subpanel(&self, _cx: &mut Context<Self>) -> Stateful<Div> {
        div()
    }

    pub(super) fn close_nav_popups(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> bool {
        false
    }

    pub(super) fn ordered_nav_targets(
        &self,
    ) -> Vec<(crate::browser::commands::PanelShortcutTarget, Option<usize>)> {
        Vec::new()
    }

    pub(super) fn numbered_nav_target(
        &self,
        _index: usize,
    ) -> Option<crate::browser::commands::PanelShortcutTarget> {
        None
    }

    pub(super) fn reveal_nav_target(
        &mut self,
        _target: crate::browser::commands::PanelShortcutTarget,
    ) {
    }

    pub(super) fn sidebar_footer_height(&self) -> Pixels {
        px(0.)
    }

    pub(super) fn schedule_temporary_panel_close(
        &mut self,
        _hovered: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }
}
