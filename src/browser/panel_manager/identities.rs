//! Native container editor (the `containers` feature).

use std::sync::Arc;

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use super::editor::{cancel_button, error_text, field_label, heading, popup_button};
use super::site_editor::{input, next_color, next_item};
use super::{Browser, PanelPopup};
use crate::browser::controls::well;
use crate::browser::style;
use crate::browser_app;
use crate::containers::{Container, ContainerId, Containers};
use crate::engine::{Command, TabId};
use crate::panel_layout::PanelIcon;
use crate::prefs::Prefs;
use crate::tabs::PanelId;

pub(in crate::browser) enum IdentityPopup {
    List,
    Edit(Box<ContainerEditor>),
}

pub(in crate::browser) struct ContainerEditor {
    draft: Container,
    name: Entity<InputState>,
    sites: Entity<InputState>,
    proxy: Entity<InputState>,
    agent: Entity<InputState>,
    launch: ContainerLaunch,
    confirm_remove: bool,
    error: Option<String>,
}

enum ContainerLaunch {
    List,
    NewTab(PanelId),
    Reopen(Vec<TabId>),
}

impl Browser {
    pub(in crate::browser) fn ordered_containers(&self) -> Vec<&Container> {
        self.containers
            .ordered(self.prefs.borrow().bool("containers.sort_by_name"))
    }

    pub(in crate::browser) fn show_container_list(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.panel_popup = Some(PanelPopup::Identities(IdentityPopup::List));
        self.focus_content(window, cx);
        cx.notify();
    }

    pub(in crate::browser) fn edit_container(
        &mut self,
        id: Option<&str>,
        launch: Option<PanelId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let draft = match id {
            Some(id) => match self.containers.find(id) {
                Some(entry) => entry.clone(),
                None => return,
            },
            None => Container::draft(),
        };
        let launch = launch.map_or(ContainerLaunch::List, ContainerLaunch::NewTab);
        self.open_container_editor(draft, launch, window, cx);
    }

    pub(in crate::browser) fn edit_container_for_reopen(
        &mut self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_container_editor(
            Container::draft(),
            ContainerLaunch::Reopen(ids.to_vec()),
            window,
            cx,
        );
    }

    fn open_container_editor(
        &mut self,
        draft: Container,
        launch: ContainerLaunch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = Box::new(ContainerEditor::new(draft, launch, window, cx));
        self.panel_popup = Some(PanelPopup::Identities(IdentityPopup::Edit(editor)));
        cx.notify();
    }

    pub(in crate::browser) fn open_explicit_container_tab(
        &mut self,
        panel: PanelId,
        container: Option<ContainerId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let placement = self.new_tab_button_placement();
        let Some(tab) = self.create_web_tab_in(panel, placement, container, window, cx) else {
            return;
        };
        self.select_tab(tab, window, cx);
        self.scroll_to_new_tab(tab);
        self.focus_address(&crate::browser::FocusAddress, window, cx);
    }

    fn commit_container_editor(
        &mut self,
        remove: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(PanelPopup::Identities(IdentityPopup::Edit(mut editor))) = self.panel_popup.take()
        else {
            return;
        };
        let result = if remove {
            self.remove_container_from_editor(&mut editor, window, cx)
        } else {
            self.save_container_from_editor(&editor, cx).map(Some)
        };
        match result {
            Ok(Some(id)) => self.apply_container_launch(editor.launch, id, window, cx),
            Ok(None) => {
                self.panel_popup = Some(PanelPopup::Identities(IdentityPopup::Edit(editor)))
            }
            Err(error) => {
                editor.error = Some(error);
                self.panel_popup = Some(PanelPopup::Identities(IdentityPopup::Edit(editor)));
            }
        }
        cx.notify();
    }

    fn apply_container_launch(
        &mut self,
        launch: ContainerLaunch,
        id: ContainerId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match launch {
            ContainerLaunch::List => self.show_container_list(window, cx),
            ContainerLaunch::NewTab(panel) => {
                self.open_explicit_container_tab(panel, Some(id), window, cx)
            }
            ContainerLaunch::Reopen(ids) => {
                self.reopen_menu_tabs(&ids, Some(id), window, cx);
                self.focus_content(window, cx);
            }
        }
    }

    fn save_container_from_editor(
        &mut self,
        editor: &ContainerEditor,
        cx: &mut Context<Self>,
    ) -> Result<ContainerId, String> {
        let mut config = (*self.containers).clone();
        let id = config.edit(editor.read_inputs(cx))?;
        self.persist_containers(config, cx)?;
        Ok(id)
    }

    fn remove_container_from_editor(
        &mut self,
        editor: &mut ContainerEditor,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Option<ContainerId>, String> {
        if !editor.confirm_remove {
            editor.confirm_remove = true;
            editor.error = None;
            return Ok(None);
        }
        let id = editor.draft.id.clone();
        let mut config = (*self.containers).clone();
        config.remove(&id)?;
        self.save_removed_container(&config, &id)?;
        let config = self.publish_containers(config, cx);
        self.close_removed_container_tabs(&id, window, cx);
        let removed = id.clone();
        browser_app::update_other_windows(
            self.window_controls.id,
            cx,
            move |browser, window, cx| {
                browser.set_containers(config.clone(), cx);
                browser.close_removed_container_tabs(&removed, window, cx);
            },
        );
        Ok(Some(id))
    }

    fn save_removed_container(&self, config: &Containers, id: &str) -> Result<(), String> {
        let path = Prefs::default_path().with_file_name("containers.toml");
        config.save(&path)?;
        let cleared = self.prefs.borrow_mut().clear_panel_container(id);
        if let Err(error) = cleared {
            self.containers.save(&path).map_err(|rollback| {
                format!("Clear panel references: {error}; restore containers: {rollback}")
            })?;
            return Err(error);
        }
        Ok(())
    }

    fn close_removed_container_tabs(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids: Vec<_> = self
            .tabs
            .iter()
            .filter_map(|(&tab, state)| (state.container.as_deref() == Some(id)).then_some(tab))
            .collect();
        if ids.is_empty() {
            return;
        }
        if ids.len() == self.tabs.len() {
            self.open_explicit_container_tab(self.active_panel, None, window, cx);
        }
        self.close_tabs_for_removed_panel(&ids, window, cx);
    }

    pub(super) fn persist_containers(
        &mut self,
        config: Containers,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        config.save(&Prefs::default_path().with_file_name("containers.toml"))?;
        let config = self.publish_containers(config, cx);
        browser_app::update_other_windows(self.window_controls.id, cx, move |browser, _, cx| {
            browser.set_containers(config.clone(), cx);
        });
        Ok(())
    }

    fn publish_containers(
        &mut self,
        config: Containers,
        cx: &mut Context<Self>,
    ) -> Arc<Containers> {
        let config = Arc::new(config);
        self.engine.send(Command::UpdateContainers(config.clone()));
        browser_app::update_profile_containers(config.clone(), cx);
        self.set_containers(config.clone(), cx);
        config
    }

    pub(crate) fn set_containers(&mut self, config: Arc<Containers>, cx: &mut Context<Self>) {
        self.containers = config;
        let targets = self.additional_address_targets();
        self.toolbar
            .update(cx, |toolbar, _| toolbar.set_address_targets(targets));
        cx.notify();
    }

    pub(super) fn render_identity_popup(
        &self,
        popup: &IdentityPopup,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match popup {
            IdentityPopup::List => self.render_container_list(cx).into_any_element(),
            IdentityPopup::Edit(editor) => editor.render(cx).into_any_element(),
        }
    }

    fn render_container_list(&self, cx: &mut Context<Self>) -> Div {
        v_flex()
            .gap_1()
            .child(heading("Manage containers"))
            .children(
                self.ordered_containers()
                    .into_iter()
                    .enumerate()
                    .map(|(index, entry)| {
                        let id = entry.id.clone();
                        popup_button(("edit-container", index), entry.name.clone())
                            .aria_label(format!("Edit container {}", entry.name))
                            .child(crate::browser::sidebar::icon_svg(
                                PanelIcon::container_icon(&entry.icon).asset(),
                                16.,
                                style::marker_color(entry.color, style::is_dark()),
                            ))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.edit_container(Some(&id), None, window, cx)
                            }))
                    }),
            )
            .child(popup_button("new-container", "New container").on_click(
                cx.listener(|this, _, window, cx| this.edit_container(None, None, window, cx)),
            ))
            .child(cancel_button(cx))
    }
}

impl ContainerEditor {
    fn new(
        draft: Container,
        launch: ContainerLaunch,
        window: &mut Window,
        cx: &mut Context<Browser>,
    ) -> Self {
        let name = input(&draft.name, window, cx);
        name.update(cx, |input, cx| input.focus(window, cx));
        Self {
            name,
            sites: input(&draft.sites.join(" "), window, cx),
            proxy: input(draft.proxy.as_deref().unwrap_or_default(), window, cx),
            agent: input(&draft.user_agent, window, cx),
            draft,
            launch,
            confirm_remove: false,
            error: None,
        }
    }

    fn read_inputs(&self, cx: &App) -> Container {
        let proxy = self.proxy.read(cx).value();
        let proxy = proxy.trim();
        Container {
            name: self.name.read(cx).value().trim().into(),
            sites: self
                .sites
                .read(cx)
                .value()
                .split_whitespace()
                .map(str::to_owned)
                .collect(),
            proxy: (!proxy.is_empty()).then(|| proxy.to_owned()),
            user_agent: self.agent.read(cx).value().trim().to_owned(),
            ..self.draft.clone()
        }
    }

    fn render(&self, cx: &mut Context<Browser>) -> Div {
        let new = self.draft.id.is_empty();
        v_flex()
            .gap_1()
            .child(heading(if new {
                "New container"
            } else {
                "Edit container"
            }))
            .child(field_label("Container name"))
            .child(well(Input::new(&self.name).small(), &self.name, cx))
            .child(
                h_flex()
                    .gap_1()
                    .child(self.color_button(cx))
                    .child(self.icon_button(cx)),
            )
            .child(field_label("Site hosts (space-separated)"))
            .child(well(Input::new(&self.sites).small(), &self.sites, cx))
            .child(field_label("Proxy URL (empty for direct)"))
            .child(well(Input::new(&self.proxy).small(), &self.proxy, cx))
            .child(field_label("User agent (optional)"))
            .child(well(Input::new(&self.agent).small(), &self.agent, cx))
            .children(self.confirm_remove.then_some(
                "This closes its tabs and clears panel references. Site data stays on disk.",
            ))
            .children(self.error.as_deref().map(error_text))
            .child(self.buttons(new, cx))
    }

    fn icon_button(&self, cx: &mut Context<Browser>) -> Stateful<Div> {
        let icon = PanelIcon::container_icon(&self.draft.icon);
        popup_button("container-icon", icon.label())
            .aria_label(format!("Icon: {}", icon.label()))
            .on_click(cx.listener(|this, _, _, cx| {
                if let Some(PanelPopup::Identities(IdentityPopup::Edit(editor))) =
                    &mut this.panel_popup
                {
                    let current = PanelIcon::container_icon(&editor.draft.icon);
                    let next = next_item(PanelIcon::ALL, Some(&current))
                        .copied()
                        .unwrap_or_default();
                    editor.draft.icon = next.asset_name().into();
                    cx.notify();
                }
            }))
    }

    fn color_button(&self, cx: &mut Context<Browser>) -> Stateful<Div> {
        popup_button("container-color", format!("Color: {:?}", self.draft.color)).on_click(
            cx.listener(|this, _, _, cx| {
                if let Some(PanelPopup::Identities(IdentityPopup::Edit(editor))) =
                    &mut this.panel_popup
                {
                    editor.draft.color = next_color(editor.draft.color);
                    cx.notify();
                }
            }),
        )
    }

    fn buttons(&self, new: bool, cx: &mut Context<Browser>) -> Div {
        let remove = if self.confirm_remove {
            "Confirm remove"
        } else {
            "Remove"
        };
        h_flex()
            .flex_wrap()
            .gap_1()
            .child(cancel_button(cx))
            .child(
                popup_button("commit-container", if new { "Create" } else { "Save" }).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.commit_container_editor(false, window, cx)
                    }),
                ),
            )
            .children((!new).then(|| {
                popup_button("remove-container", remove).on_click(
                    cx.listener(|this, _, window, cx| {
                        this.commit_container_editor(true, window, cx)
                    }),
                )
            }))
    }
}
