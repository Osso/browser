use super::*;

impl Browser {
    pub(in crate::browser) fn current_panel_target(&self) -> PanelShortcutTarget {
        self.shown_panel_target()
    }

    pub(in crate::browser) fn shown_panel_target(&self) -> PanelShortcutTarget {
        PanelShortcutTarget::View(self.current_destination())
    }

    pub(in crate::browser) fn activate_panel_target(
        &mut self,
        _target: PanelShortcutTarget,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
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

    pub(in crate::browser) fn shown_tab_list(&self) -> &ListState {
        &self.commands.scroll
    }

    #[cfg(feature = "bookmarks")]
    pub(super) fn open_bookmarks_shortcut(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }
}
