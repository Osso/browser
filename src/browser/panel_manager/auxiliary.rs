//! Configurable bookmark and history panel identities.

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use super::editor::{cancel_button, error_text, field_label, heading, popup_button};
use super::{Browser, PanelPopup};
use crate::browser::SidebarView;
use crate::containers::ContainerColor;
use crate::panel_layout::{AuxiliaryPanel, AuxiliaryPanelKind, PanelIcon};
use crate::tabs::PanelId;

pub(in crate::browser) struct AuxiliaryEditor {
    panel: AuxiliaryPanel,
    name: Entity<InputState>,
    error: Option<String>,
}

impl Browser {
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
        let (name, icon) = match kind {
            AuxiliaryPanelKind::Bookmarks => ("Bookmarks", PanelIcon::Books),
            AuxiliaryPanelKind::History => ("History", PanelIcon::Search),
        };
        let panel = AuxiliaryPanel {
            id: usize::MAX,
            kind,
            name: name.into(),
            icon,
            color: ContainerColor::Toolbar,
            root: None,
            recent: false,
            auto_convert: false,
            hidden: false,
            source_tabs: None,
            source_nav_index: None,
        };
        self.show_auxiliary_editor(panel, window, cx);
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
        let name = cx.new(|cx| InputState::new(window, cx));
        name.update(cx, |input, cx| {
            input.set_value(panel.name.clone(), window, cx);
            input.focus(window, cx);
            input.select_all(window, cx);
        });
        self.panel_popup = Some(PanelPopup::Auxiliary(AuxiliaryEditor {
            panel,
            name,
            error: None,
        }));
        cx.notify();
    }

    fn commit_auxiliary_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(PanelPopup::Auxiliary(mut editor)) = self.panel_popup.take() else {
            return;
        };
        editor.panel.name = editor.name.read(cx).value().trim().into();
        match self.save_auxiliary_panel(editor.panel.clone(), cx) {
            Ok(id) => self.select_auxiliary_panel(id, window, cx),
            Err(error) => {
                editor.error = Some(error.to_string());
                self.panel_popup = Some(PanelPopup::Auxiliary(editor));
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
            .child(Input::new(&editor.name).small())
            .child(editor.choices(cx))
            .children(editor.error.as_deref().map(error_text))
            .child(h_flex().gap_1().child(cancel_button(cx)).child(
                popup_button("save-aux-panel", if creating { "Create" } else { "Save" }).on_click(
                    cx.listener(|this, _, window, cx| this.commit_auxiliary_editor(window, cx)),
                ),
            ))
    }
}

impl AuxiliaryEditor {
    fn choices(&self, cx: &mut Context<Browser>) -> Div {
        v_flex()
            .gap_1()
            .child(
                popup_button("aux-icon", format!("Icon: {}", self.panel.icon.label())).on_click(
                    cx.listener(|browser, _, _, cx| {
                        if let Some(PanelPopup::Auxiliary(editor)) = &mut browser.panel_popup {
                            let next = super::identities::next_item(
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
                    cx.listener(|browser, _, _, cx| {
                        if let Some(PanelPopup::Auxiliary(editor)) = &mut browser.panel_popup {
                            editor.panel.color = super::identities::next_color(editor.panel.color);
                            cx.notify();
                        }
                    }),
                ),
            )
    }
}

fn view(kind: AuxiliaryPanelKind) -> SidebarView {
    match kind {
        AuxiliaryPanelKind::Bookmarks => SidebarView::Bookmarks,
        AuxiliaryPanelKind::History => SidebarView::History,
    }
}
