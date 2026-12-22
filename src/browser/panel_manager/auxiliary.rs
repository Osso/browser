//! Configurable bookmark and history panel identities.

use std::time::Duration;

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use super::editor::{cancel_form_button, error_text, field_label, heading, popup_button};
use super::{Browser, PanelPopup};
use crate::browser::SidebarView;
use crate::browser::controls::well;
use crate::panel_layout::{AuxiliaryPanel, AuxiliaryPanelKind, CustomPanelIcon, PanelIcon};
use crate::tabs::PanelId;

pub(in crate::browser) struct AuxiliaryEditor {
    panel: AuxiliaryPanel,
    name: Entity<InputState>,
    custom_icon: Entity<InputState>,
    error: Option<String>,
}

const TEMPORARY_PANEL_DELAY: Duration = Duration::from_millis(300);

impl Browser {
    pub(in crate::browser) fn schedule_temporary_panel_close(
        &mut self,
        hovered: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.nav_popups.temporary_panel = None;
        if hovered || self.sidebar_search_has_query(cx) {
            return;
        }
        let Some(panel) = self
            .active_auxiliary_panel()
            .filter(|panel| panel.temporary)
        else {
            return;
        };
        self.nav_popups.temporary_panel = Some(cx.spawn_in(window, async move |browser, cx| {
            cx.background_executor().timer(TEMPORARY_PANEL_DELAY).await;
            let _ = browser.update_in(cx, |this, window, cx| {
                this.close_temporary_panel(panel.id, window, cx);
            });
        }));
    }

    fn close_temporary_panel(&mut self, id: PanelId, window: &mut Window, cx: &mut Context<Self>) {
        let Some(panel) = self.active_auxiliary_panel() else {
            return;
        };
        if panel.id != id || !panel.temporary || self.sidebar_search_has_query(cx) {
            return;
        }
        self.active_auxiliary = None;
        self.show_sidebar_view(SidebarView::Tabs, window, cx);
    }

    pub(in crate::browser) fn active_auxiliary_panel(&self) -> Option<AuxiliaryPanel> {
        let panel = self.auxiliary_panel(self.active_auxiliary?)?;
        (view(panel.kind) == self.sidebar_view).then_some(panel)
    }

    pub(in crate::browser) fn auxiliary_panel(&self, id: PanelId) -> Option<AuxiliaryPanel> {
        self.prefs
            .borrow()
            .panel_layout()
            .find_auxiliary(id)
            .cloned()
    }

    pub(in crate::browser) fn save_auxiliary_panel(
        &mut self,
        panel: AuxiliaryPanel,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<PanelId> {
        let mut layout = self.panel_layout();
        let id = layout.save_auxiliary(panel);
        self.prefs
            .borrow_mut()
            .save_panel_layout(layout)
            .map_err(anyhow::Error::msg)?;
        cx.refresh_windows();
        Ok(id)
    }

    pub(in crate::browser) fn select_auxiliary_panel(
        &mut self,
        id: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.auxiliary_panel(id) else {
            return;
        };
        self.active_auxiliary = Some(id);
        self.show_sidebar_view(view(panel.kind), window, cx);
    }

    pub(in crate::browser) fn create_auxiliary_panel_popup(
        &mut self,
        kind: AuxiliaryPanelKind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_auxiliary_editor(AuxiliaryPanel::new(kind), window, cx);
    }

    pub(in crate::browser) fn edit_auxiliary_panel_popup(
        &mut self,
        id: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(panel) = self.auxiliary_panel(id) {
            self.show_auxiliary_editor(panel, window, cx);
        }
    }

    pub(in crate::browser) fn show_auxiliary_editor(
        &mut self,
        panel: AuxiliaryPanel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = AuxiliaryEditor::new(panel, window, cx);
        editor.focus(window, cx);
        self.panel_popup = Some(PanelPopup::Auxiliary(editor));
        cx.notify();
    }

    fn commit_auxiliary_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((place, PanelPopup::Auxiliary(mut editor))) = self.take_panel_form(window) else {
            return;
        };
        let result = editor.read_inputs(cx).and_then(|()| {
            self.save_auxiliary_panel(editor.panel.clone(), cx)
                .map_err(|error| error.to_string())
        });
        match result {
            Ok(id) => {
                self.finish_panel_form(place, window, cx);
                if !place.is_popup() {
                    self.select_auxiliary_panel(id, window, cx);
                }
            }
            Err(error) => {
                editor.error = Some(error);
                self.restore_panel_form(place, PanelPopup::Auxiliary(editor));
            }
        }
        cx.notify();
    }

    pub(in crate::browser) fn set_auxiliary_panel_hidden(
        &mut self,
        id: PanelId,
        hidden: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(mut panel) = self.auxiliary_panel(id) else {
            return;
        };
        panel.hidden = hidden;
        if let Err(error) = self.save_auxiliary_panel(panel, cx) {
            log::error!("hide auxiliary panel {id}: {error}");
        }
    }

    pub(in crate::browser) fn remove_auxiliary_panel(
        &mut self,
        id: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mut layout = self.panel_layout();
        layout.remove_auxiliary(id);
        if let Err(error) = self.prefs.borrow_mut().save_panel_layout(layout) {
            log::error!("remove auxiliary panel {id}: {error}");
            return;
        }
        if self.active_auxiliary == Some(id) {
            self.active_auxiliary = None;
            self.show_sidebar_view(SidebarView::Tabs, window, cx);
        }
        cx.refresh_windows();
    }

    pub(super) fn render_auxiliary_editor(
        &self,
        editor: &AuxiliaryEditor,
        cx: &mut Context<Self>,
    ) -> Div {
        let creating = editor.panel.id == usize::MAX;
        v_flex()
            .gap_1()
            .child(heading(if creating {
                "New auxiliary panel"
            } else {
                "Panel settings"
            }))
            .child(field_label("Panel name"))
            .child(well(Input::new(&editor.name).small(), &editor.name, cx))
            .child(editor.choices(cx))
            .child(field_label("Custom icon (optional)"))
            .child(well(
                Input::new(&editor.custom_icon).small(),
                &editor.custom_icon,
                cx,
            ))
            .child(editor.behavior_flags(cx))
            .children(editor.error.as_deref().map(error_text))
            .child(h_flex().gap_1().child(cancel_form_button(cx)).child(
                popup_button("save-aux-panel", if creating { "Create" } else { "Save" }).on_click(
                    cx.listener(|this, _, window, cx| this.commit_auxiliary_editor(window, cx)),
                ),
            ))
    }
}

impl AuxiliaryEditor {
    pub(super) fn new(
        panel: AuxiliaryPanel,
        window: &mut Window,
        cx: &mut Context<Browser>,
    ) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx));
        name.update(cx, |input, cx| {
            input.set_value(panel.name.clone(), window, cx)
        });
        let custom = panel
            .custom_icon
            .as_ref()
            .map(CustomPanelIcon::editor_value);
        let custom_icon =
            cx.new(|cx| InputState::new(window, cx).placeholder("text:ABC or file:/path/to/icon"));
        custom_icon.update(cx, |state, cx| {
            state.set_value(custom.unwrap_or_default(), window, cx)
        });
        Self {
            panel,
            name,
            custom_icon,
            error: None,
        }
    }

    pub(super) fn focus(&self, window: &mut Window, cx: &mut Context<Browser>) {
        self.name.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    fn read_inputs(&mut self, cx: &App) -> Result<(), String> {
        self.panel.name = self.name.read(cx).value().trim().into();
        self.panel.custom_icon = CustomPanelIcon::parse(&self.custom_icon.read(cx).value())?;
        Ok(())
    }

    fn behavior_flags(&self, cx: &mut Context<Browser>) -> Div {
        v_flex()
            .gap_1()
            .child(Self::flag(
                "Lock panel",
                self.panel.locked_panel,
                |panel| &mut panel.locked_panel,
                cx,
            ))
            .child(Self::flag(
                "Temporary panel",
                self.panel.temporary,
                |panel| &mut panel.temporary,
                cx,
            ))
            .child(Self::flag(
                "Skip when cycling",
                self.panel.skip_on_switching,
                |panel| &mut panel.skip_on_switching,
                cx,
            ))
    }

    fn flag(
        label: &'static str,
        on: bool,
        access: fn(&mut AuxiliaryPanel) -> &mut bool,
        cx: &mut Context<Browser>,
    ) -> Stateful<Div> {
        let state = if on { "On" } else { "Off" };
        popup_button(label, format!("{label}: {state}"))
            .role(Role::CheckBox)
            .aria_label(label)
            .aria_toggled(on.into())
            .on_click(cx.listener(move |browser, _, window, cx| {
                if let Some(PanelPopup::Auxiliary(editor)) = browser.panel_form_mut(window) {
                    let choice = access(&mut editor.panel);
                    *choice = !*choice;
                    cx.notify();
                }
            }))
    }

    fn choices(&self, cx: &mut Context<Browser>) -> Div {
        v_flex()
            .gap_1()
            .child(
                popup_button("aux-icon", format!("Icon: {}", self.panel.icon.label())).on_click(
                    cx.listener(|browser, _, window, cx| {
                        if let Some(PanelPopup::Auxiliary(editor)) = browser.panel_form_mut(window)
                        {
                            let next = super::site_editor::next_item(
                                PanelIcon::ALL,
                                Some(&editor.panel.icon),
                            );
                            editor.panel.icon = next.copied().unwrap_or_default();
                            cx.notify();
                        }
                    }),
                ),
            )
            .child(
                popup_button("aux-color", format!("Color: {:?}", self.panel.color)).on_click(
                    cx.listener(|browser, _, window, cx| {
                        if let Some(PanelPopup::Auxiliary(editor)) = browser.panel_form_mut(window)
                        {
                            editor.panel.color = super::site_editor::next_color(editor.panel.color);
                            cx.notify();
                        }
                    }),
                ),
            )
    }
}

fn view(kind: AuxiliaryPanelKind) -> SidebarView {
    match kind {
        #[cfg(feature = "bookmarks")]
        AuxiliaryPanelKind::Bookmarks => SidebarView::Bookmarks,
        #[cfg(not(feature = "bookmarks"))]
        AuxiliaryPanelKind::Bookmarks => {
            unreachable!("bookmark panels are omitted without the bookmarks feature")
        }
        AuxiliaryPanelKind::History => SidebarView::History,
    }
}
