//! Shared panel settings forms for the sidebar, tabs, and popup windows.

use std::collections::HashMap;

use gpui_kit::component::v_flex;
use gpui_kit::*;

use super::{Browser, EditTarget, PanelPopup, auxiliary::AuxiliaryEditor, editor::Editor};
use crate::browser::{CONFIG_URL, style};
use crate::engine::TabId;
#[cfg(feature = "bookmarks")]
use crate::panel_layout::{AuxiliaryPanel, AuxiliaryPanelKind};
use crate::tabs::PanelId;

const PREFIX: &str = "about:panel-settings/";

pub(in crate::browser) enum PanelSettingsTarget {
    Tabs(PanelId),
    Auxiliary(PanelId),
    #[cfg(feature = "bookmarks")]
    NewBookmarks,
}

impl PanelSettingsTarget {
    fn from_url(url: &str) -> Option<Self> {
        let path = url.strip_prefix(PREFIX)?;
        #[cfg(feature = "bookmarks")]
        if path == "new-bookmarks" {
            return Some(Self::NewBookmarks);
        }
        let (kind, id) = path.split_once('/')?;
        let id = id.parse().ok()?;
        match kind {
            "tabs" => Some(Self::Tabs(id)),
            "auxiliary" => Some(Self::Auxiliary(id)),
            _ => None,
        }
    }
}

pub(in crate::browser) fn is_panel_settings_url(url: &str) -> bool {
    PanelSettingsTarget::from_url(url).is_some()
}

pub(in crate::browser) type PanelSettings = HashMap<TabId, PanelPopup>;

#[derive(Clone, Copy)]
pub(super) enum FormLocation {
    Sidebar,
    Page(TabId),
    Popup(WindowId),
}

impl FormLocation {
    pub(super) fn is_popup(self) -> bool {
        matches!(self, Self::Popup(_))
    }
}

impl Browser {
    pub(in crate::browser) fn ensure_panel_settings_form(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = PanelSettingsTarget::from_url(self.active_url()) else {
            return;
        };
        if self.panel_settings.contains_key(&self.active) {
            return;
        }
        let form = self.build_settings_form(target, window, cx);
        self.panel_settings
            .extend(form.map(|form| (self.active, form)));
    }

    pub(super) fn build_settings_form(
        &self,
        target: PanelSettingsTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<PanelPopup> {
        let panel = match target {
            PanelSettingsTarget::Tabs(id) => {
                let panel = self.panel_exists(id).then(|| self.panel_edit_draft(id))?;
                return Some(PanelPopup::Edit(Editor::new(
                    EditTarget::Existing,
                    panel,
                    window,
                    cx,
                )));
            }
            PanelSettingsTarget::Auxiliary(id) => self.auxiliary_panel(id)?,
            #[cfg(feature = "bookmarks")]
            PanelSettingsTarget::NewBookmarks => AuxiliaryPanel::new(AuxiliaryPanelKind::Bookmarks),
        };
        Some(PanelPopup::Auxiliary(AuxiliaryEditor::new(
            panel, window, cx,
        )))
    }

    pub(in crate::browser) fn focus_panel_settings(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        focus_form(self.panel_settings.get(&self.active), window, cx);
    }

    pub(in crate::browser) fn render_panel_settings_page(
        &self,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.render_settings_form(self.panel_settings.get(&self.active), cx)
            .children(self.panel_popup.is_some().then(|| settings_backdrop(cx)))
            .into_any_element()
    }

    pub(super) fn render_settings_form(
        &self,
        form: Option<&PanelPopup>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let form = match form {
            Some(PanelPopup::Edit(editor)) => {
                self.render_panel_editor(editor, cx).into_any_element()
            }
            Some(PanelPopup::Auxiliary(editor)) => {
                self.render_auxiliary_editor(editor, cx).into_any_element()
            }
            _ => div().child("Panel not found").into_any_element(),
        };
        v_flex()
            .id("panel-settings-page")
            .size_full()
            .overflow_y_scroll()
            .p_6()
            .items_center()
            .relative()
            .bg(style::frame_bg())
            .child(
                div()
                    .w_full()
                    .max_w(style::scaled_px(560.))
                    .flex_none()
                    .child(form),
            )
    }

    fn panel_form_location(&self, window: &Window) -> FormLocation {
        let id = window.window_handle().window_id();
        if id != self.window_controls.id {
            FormLocation::Popup(id)
        } else if self.panel_popup.is_some() {
            FormLocation::Sidebar
        } else {
            FormLocation::Page(self.active)
        }
    }

    pub(super) fn panel_form_mut(&mut self, window: &Window) -> Option<&mut PanelPopup> {
        match self.panel_form_location(window) {
            FormLocation::Sidebar => self.panel_popup.as_mut(),
            FormLocation::Page(tab) => self.panel_settings.get_mut(&tab),
            FormLocation::Popup(id) => self.panel_settings_windows.get_mut(&id),
        }
    }

    pub(super) fn take_panel_form(
        &mut self,
        window: &Window,
    ) -> Option<(FormLocation, PanelPopup)> {
        let place = self.panel_form_location(window);
        let form = match place {
            FormLocation::Sidebar => self.panel_popup.take(),
            FormLocation::Page(tab) => self.panel_settings.remove(&tab),
            FormLocation::Popup(id) => self.panel_settings_windows.remove(&id),
        }?;
        Some((place, form))
    }

    pub(super) fn restore_panel_form(&mut self, place: FormLocation, form: PanelPopup) {
        match place {
            FormLocation::Sidebar => self.panel_popup = Some(form),
            FormLocation::Page(tab) => {
                self.panel_settings.insert(tab, form);
            }
            FormLocation::Popup(id) => {
                self.panel_settings_windows.insert(id, form);
            }
        }
    }

    pub(super) fn finish_panel_form(
        &mut self,
        place: FormLocation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match place {
            FormLocation::Page(tab) if self.active == tab => {
                self.load(CONFIG_URL.into(), window, cx)
            }
            FormLocation::Popup(_) => window.remove_window(),
            _ => self.focus_content(window, cx),
        }
    }

    pub(super) fn cancel_panel_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some((place, _)) = self.take_panel_form(window) {
            self.finish_panel_form(place, window, cx);
            cx.notify();
        }
    }
}

pub(super) fn focus_form(
    form: Option<&PanelPopup>,
    window: &mut Window,
    cx: &mut Context<Browser>,
) {
    match form {
        Some(PanelPopup::Edit(editor)) => editor.focus(window, cx),
        Some(PanelPopup::Auxiliary(editor)) => editor.focus(window, cx),
        _ => {}
    }
}

fn settings_backdrop(cx: &mut Context<Browser>) -> Div {
    div()
        .absolute()
        .inset_0()
        .occlude()
        .on_any_mouse_down(cx.listener(|this, _, window, cx| {
            cx.stop_propagation();
            this.close_panel_popup(window, cx);
        }))
}

#[cfg(test)]
mod tests {
    use super::is_panel_settings_url;

    #[test]
    fn panel_settings_urls_name_a_known_kind_and_numeric_id() {
        for url in [
            #[cfg(feature = "bookmarks")]
            "about:panel-settings/new-bookmarks",
            "about:panel-settings/tabs/4",
            "about:panel-settings/auxiliary/12",
        ] {
            assert!(is_panel_settings_url(url), "{url}");
        }
        for url in [
            "about:panel-settings/tabs",
            "about:panel-settings/tabs/x",
            "about:panel-settings/history/3",
            #[cfg(feature = "bookmarks")]
            "about:panel-settings/new-bookmarks/1",
            "about:config/tabs/4",
        ] {
            assert!(!is_panel_settings_url(url), "{url}");
        }
    }
}
