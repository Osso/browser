//! Panels-off stubs for the panel editor/settings forms. The full forms
//! live in `editor`, `settings`, `settings_window` and `auxiliary`, which
//! are compiled only with the `panels` feature.

use std::collections::HashMap;

use gpui_kit::*;

use super::Browser;
use crate::engine::TabId;
use crate::panel_layout::AuxiliaryPanel;
use crate::tabs::PanelId;

pub(super) enum PanelPopup {}

#[derive(Clone, Copy)]
pub(super) enum PanelSettingsTarget {
    Tabs(PanelId),
    Auxiliary(PanelId),
    NewBookmarks,
}

pub(super) fn is_panel_settings_url(_url: &str) -> bool {
    false
}

pub(super) type PanelSettings = HashMap<TabId, PanelPopup>;

impl Browser {
    pub(super) fn auxiliary_panel(&self, _id: PanelId) -> Option<AuxiliaryPanel> {
        None
    }

    pub(super) fn active_auxiliary_panel(&self) -> Option<AuxiliaryPanel> {
        None
    }

    pub(super) fn save_auxiliary_panel(
        &mut self,
        _panel: AuxiliaryPanel,
        _cx: &mut Context<Self>,
    ) -> anyhow::Result<PanelId> {
        Ok(0)
    }

    pub(super) fn select_auxiliary_panel(
        &mut self,
        _id: PanelId,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    pub(super) fn create_auxiliary_panel_popup(
        &mut self,
        _kind: crate::panel_layout::AuxiliaryPanelKind,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    pub(super) fn edit_auxiliary_panel_popup(
        &mut self,
        _id: PanelId,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    pub(super) fn show_auxiliary_editor(
        &mut self,
        _panel: AuxiliaryPanel,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    pub(super) fn set_auxiliary_panel_hidden(
        &mut self,
        _id: PanelId,
        _hidden: bool,
        _cx: &mut Context<Self>,
    ) {
    }

    pub(super) fn remove_auxiliary_panel(
        &mut self,
        _id: PanelId,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    pub(super) fn schedule_temporary_panel_close(
        &mut self,
        _hovered: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    pub(super) fn open_panel_settings_window(
        &mut self,
        _target: PanelSettingsTarget,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    pub(super) fn ensure_panel_settings_form(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }

    pub(super) fn focus_panel_settings(&self, _window: &mut Window, _cx: &mut Context<Self>) {}

    pub(super) fn render_panel_settings_page(&self, _cx: &mut Context<Self>) -> AnyElement {
        div().into_any_element()
    }

    pub(super) fn render_panel_popup(&self, _cx: &mut Context<Self>) -> Option<AnyElement> {
        None
    }

    pub(super) fn close_panel_popup(
        &mut self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> bool {
        false
    }

    pub(super) fn remove_panel_popup(
        &mut self,
        _panel: PanelId,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) {
    }
}
