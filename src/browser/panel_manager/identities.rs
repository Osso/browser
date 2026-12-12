//! Native container and current-site editors.

use std::sync::Arc;

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::*;

use super::editor::{cancel_button, error_text, field_label, heading, popup_button};
use super::{Browser, PanelPopup};
use crate::browser_app;
use crate::containers::{Container, ContainerColor, ContainerId, Containers};
use crate::engine::{Command, TabId};
use crate::panel_layout::{MoveRule, PanelIcon};
use crate::prefs::Prefs;
use crate::tabs::PanelId;

pub(in crate::browser) enum IdentityPopup {
    List,
    Edit(ContainerEditor),
    Site(SiteEditor),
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

pub(in crate::browser) struct SiteEditor {
    tab: TabId,
    host: String,
    url_pattern: Entity<InputState>,
    saved_pattern: Option<String>,
    container: Option<ContainerId>,
    panel: Option<PanelId>,
    top_level_only: bool,
    error: Option<String>,
}

fn input(value: &str, window: &mut Window, cx: &mut Context<Browser>) -> Entity<InputState> {
    let state = cx.new(|cx| InputState::new(window, cx));
    state.update(cx, |input, cx| {
        input.set_value(value.to_owned(), window, cx)
    });
    state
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
        #[cfg(not(feature = "panels"))]
        {
            let _ = (window, cx);
            return;
        }
        #[cfg(feature = "panels")]
        {
            self.panel_popup = Some(PanelPopup::Identities(IdentityPopup::List));
        }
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
        #[cfg(not(feature = "panels"))]
        {
            let _ = (draft, launch, window, cx);
            return;
        }
        #[cfg(feature = "panels")]
        self.open_container_editor(draft, launch, window, cx);
    }

    pub(in crate::browser) fn edit_container_for_reopen(
        &mut self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(not(feature = "panels"))]
        {
            let _ = (ids, window, cx);
            return;
        }
        #[cfg(feature = "panels")]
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
        let editor = ContainerEditor::new(draft, launch, window, cx);
        #[cfg(feature = "panels")]
        {
            self.panel_popup = Some(PanelPopup::Identities(IdentityPopup::Edit(editor)));
        }
        #[cfg(not(feature = "panels"))]
        {
            let _ = editor;
        }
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
        #[cfg(not(feature = "panels"))]
        {
            let _ = (remove, window, cx);
            return;
        }
        #[cfg(feature = "panels")]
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

    fn persist_containers(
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

    pub(in crate::browser) fn open_site_editor(
        &mut self,
        tab: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(not(feature = "panels"))]
        {
            let _ = (tab, window, cx);
            return;
        }
        #[cfg(feature = "panels")]
        let Some(uri) = self
            .tabs
            .get(&tab)
            .and_then(|tab| url::Url::parse(&tab.url).ok())
        else {
            return;
        };
        let Some(host) = uri
            .host_str()
            .filter(|_| matches!(uri.scheme(), "http" | "https"))
        else {
            return;
        };
        let host = host.trim_end_matches('.').to_owned();
        let container = self
            .containers
            .rules()
            .find(|(_, site)| *site == host)
            .map(|(id, _)| id.clone());
        let placement = self.known_site_placement(uri.as_str(), &host);
        let (panel, top_level_only, saved_pattern) = match placement {
            Some((id, rule)) => (Some(id), rule.top_level_only, Some(rule.url)),
            None => (None, false, None),
        };
        let pattern = saved_pattern
            .as_deref()
            .filter(|pattern| !is_host_rule(pattern, &host));
        let url_pattern = input(pattern.unwrap_or_default(), window, cx);
        self.panel_popup = Some(PanelPopup::Identities(IdentityPopup::Site(SiteEditor {
            tab,
            host,
            url_pattern,
            saved_pattern,
            container,
            panel,
            top_level_only,
            error: None,
        })));
        self.focus_content(window, cx);
        cx.notify();
    }

    fn known_site_placement(&self, url: &str, host: &str) -> Option<(PanelId, MoveRule)> {
        let prefs = self.prefs.borrow();
        prefs.panel_layout().panels().iter().find_map(|panel| {
            let rule = panel.move_rules.iter().find(|rule| {
                let url_only = rule.container.is_none() && !rule.disabled;
                url_only && (is_host_rule(&rule.url, host) || rule.matches(url, None, true))
            })?;
            Some((panel.id, rule.clone()))
        })
    }

    fn save_site_rule(&mut self, move_rule: bool, window: &mut Window, cx: &mut Context<Self>) {
        #[cfg(not(feature = "panels"))]
        {
            let _ = (move_rule, window, cx);
            return;
        }
        #[cfg(feature = "panels")]
        let Some(PanelPopup::Identities(IdentityPopup::Site(mut editor))) = self.panel_popup.take()
        else {
            return;
        };
        let result = if move_rule {
            self.save_site_panel_rule(&mut editor, cx)
        } else {
            let mut config = (*self.containers).clone();
            config
                .set_site(&editor.host, editor.container.as_deref())
                .and_then(|_| self.persist_containers(config, cx))
        };
        if result.is_ok() {
            self.apply_saved_site_rule(&editor, move_rule, window, cx);
        }
        editor.error = result.err();
        self.panel_popup = Some(PanelPopup::Identities(IdentityPopup::Site(editor)));
        self.focus_content(window, cx);
        cx.notify();
    }

    fn apply_saved_site_rule(
        &mut self,
        editor: &SiteEditor,
        move_rule: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if move_rule {
            self.route_tab_to_panel(editor.tab, window, cx);
        } else if let Some(container) = editor.container.clone() {
            self.reopen_menu_tabs(&[editor.tab], Some(container), window, cx);
        }
    }

    fn save_site_panel_rule(&self, editor: &mut SiteEditor, cx: &App) -> Result<(), String> {
        let mut layout = self.panel_layout();
        let draft = editor.url_pattern.read(cx).value();
        let pattern = draft.trim();
        let pattern = if pattern.is_empty() {
            host_rule(&editor.host)
        } else {
            pattern.into()
        };
        for mut panel in layout.panels().to_vec() {
            panel.move_rules.retain(|rule| {
                let edited = editor.saved_pattern.as_deref() == Some(rule.url.as_str());
                let replaced = edited || same_site_rule(&rule.url, &pattern, &editor.host);
                rule.disabled || rule.container.is_some() || !replaced
            });
            if editor.panel == Some(panel.id) {
                panel.move_rules.push(MoveRule {
                    url: pattern.clone(),
                    top_level_only: editor.top_level_only,
                    ..MoveRule::default()
                });
            }
            layout.update(panel);
        }
        self.prefs.borrow_mut().save_panel_layout(layout)?;
        editor.saved_pattern = editor.panel.map(|_| pattern);
        Ok(())
    }

    pub(super) fn render_identity_popup(
        &self,
        popup: &IdentityPopup,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        #[cfg(not(feature = "panels"))]
        {
            let _ = (popup, cx);
            return div().into_any_element();
        }
        #[cfg(feature = "panels")]
        match popup {
            IdentityPopup::List => self.render_container_list(cx).into_any_element(),
            IdentityPopup::Edit(editor) => editor.render(cx).into_any_element(),
            IdentityPopup::Site(editor) => self.render_site_editor(editor, cx).into_any_element(),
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
                            .child(crate::browser::sidebar::icon_svg(
                                PanelIcon::container_icon(&entry.icon).asset(),
                                16.,
                                self.sidebar_appearance.marker_color(entry.color),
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

    fn render_site_editor(&self, editor: &SiteEditor, cx: &mut Context<Self>) -> Div {
        v_flex()
            .gap_1()
            .child(heading("Site settings"))
            .child(editor.host.clone())
            .child(self.render_site_reopen_form(editor, cx))
            .child(self.render_site_panel_form(editor, cx))
            .children(editor.error.as_deref().map(error_text))
            .child(cancel_button(cx))
    }

    fn render_site_reopen_form(&self, editor: &SiteEditor, cx: &mut Context<Self>) -> Div {
        let entry = editor
            .container
            .as_deref()
            .and_then(|id| self.containers.find(id));
        let container = entry.map_or("No reopen rule", |entry| entry.name.as_str());
        v_flex()
            .gap_1()
            .child(field_label("Reopen matching pages in"))
            .child(
                popup_button("site-container", container.to_owned())
                    .on_click(cx.listener(|this, _, _, cx| this.cycle_site_container(cx))),
            )
            .child(
                popup_button("save-site-reopen", "Save reopen rule").on_click(
                    cx.listener(|this, _, window, cx| this.save_site_rule(false, window, cx)),
                ),
            )
    }

    fn render_site_panel_form(&self, editor: &SiteEditor, cx: &mut Context<Self>) -> Div {
        let prefs = self.prefs.borrow();
        let panel = editor.panel.and_then(|id| prefs.panel_layout().find(id));
        let panel = panel.map_or("No move rule", |panel| panel.name.as_str());
        v_flex()
            .gap_1()
            .child(field_label("Move URL pattern"))
            .child(Input::new(&editor.url_pattern).small())
            .child(field_label(
                "Text or /regexp/. Leave blank to match this host.",
            ))
            .child(field_label("Move matching tabs to"))
            .child(
                popup_button("site-panel", panel.to_owned())
                    .on_click(cx.listener(|this, _, _, cx| this.cycle_site_panel(cx))),
            )
            .child(
                popup_button(
                    "site-roots-only",
                    if editor.top_level_only {
                        "Root tabs only"
                    } else {
                        "All matching tabs"
                    },
                )
                .on_click(cx.listener(|this, _, _, cx| this.toggle_site_top_level(cx))),
            )
            .child(
                popup_button("save-site-move", "Save panel rule").on_click(
                    cx.listener(|this, _, window, cx| this.save_site_rule(true, window, cx)),
                ),
            )
    }

    fn toggle_site_top_level(&mut self, cx: &mut Context<Self>) {
        #[cfg(not(feature = "panels"))]
        {
            let _ = cx;
            return;
        }
        if let Some(PanelPopup::Identities(IdentityPopup::Site(editor))) = &mut self.panel_popup {
            editor.top_level_only = !editor.top_level_only;
            cx.notify();
        }
    }

    fn cycle_site_panel(&mut self, cx: &mut Context<Self>) {
        #[cfg(not(feature = "panels"))]
        {
            let _ = cx;
            return;
        }
        let panels = self.panel_ids();
        if let Some(PanelPopup::Identities(IdentityPopup::Site(editor))) = &mut self.panel_popup {
            editor.panel = next_item(&panels, editor.panel.as_ref()).copied();
            cx.notify();
        }
    }

    fn cycle_site_container(&mut self, cx: &mut Context<Self>) {
        #[cfg(not(feature = "panels"))]
        {
            let _ = cx;
            return;
        }
        let ids: Vec<_> = self
            .ordered_containers()
            .iter()
            .map(|item| item.id.clone())
            .collect();
        if let Some(PanelPopup::Identities(IdentityPopup::Site(editor))) = &mut self.panel_popup {
            editor.container = next_item(&ids, editor.container.as_ref()).cloned();
            cx.notify();
        }
    }
}

pub(super) fn next_item<'a, T: PartialEq>(items: &'a [T], current: Option<&T>) -> Option<&'a T> {
    match current.and_then(|id| items.iter().position(|item| item == id)) {
        Some(index) => items.get(index + 1),
        None => items.first(),
    }
}

fn host_rule(host: &str) -> String {
    // Subdomain labels may hold any character a WHATWG host allows (for example `~`).
    let host = regex::escape(host);
    format!(r"/(?i)^https?://([^/@]*@)?([^./:?#@]+\.)*{host}\.?[:/]/")
}

/// Whether saving `pattern` for `host` replaces the existing rule `existing`.
fn same_site_rule(existing: &str, pattern: &str, host: &str) -> bool {
    existing == pattern || (is_host_rule(pattern, host) && is_host_rule(existing, host))
}

/// Whether `rule` is the host default, including the form saved before symbol labels matched.
fn is_host_rule(rule: &str, host: &str) -> bool {
    let legacy = format!(
        r"/(?i)^https?://([^/@]*@)?([a-z0-9_-]+\.)*{}\.?[:/]/",
        regex::escape(host)
    );
    rule == host_rule(host) || rule == legacy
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
            .child(Input::new(&self.name).small())
            .child(
                h_flex()
                    .gap_1()
                    .child(self.color_button(cx))
                    .child(self.icon_button(cx)),
            )
            .child(field_label("Site hosts (space-separated)"))
            .child(Input::new(&self.sites).small())
            .child(field_label("Proxy URL (empty for direct)"))
            .child(Input::new(&self.proxy).small())
            .child(field_label("User agent (optional)"))
            .child(Input::new(&self.agent).small())
            .children(self.confirm_remove.then_some(
                "This closes its tabs and clears panel references. Site data stays on disk.",
            ))
            .children(self.error.as_deref().map(error_text))
            .child(self.buttons(new, cx))
    }

    fn icon_button(&self, cx: &mut Context<Browser>) -> Stateful<Div> {
        let icon = PanelIcon::container_icon(&self.draft.icon);
        popup_button("container-icon", icon.label()).on_click(cx.listener(|this, _, _, cx| {
            #[cfg(not(feature = "panels"))]
            {
                let _ = (this, cx);
                return;
            }
            #[cfg(feature = "panels")]
            if let Some(PanelPopup::Identities(IdentityPopup::Edit(editor))) = &mut this.panel_popup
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
                #[cfg(not(feature = "panels"))]
                {
                    let _ = (this, cx);
                    return;
                }
                #[cfg(feature = "panels")]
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

pub(super) fn next_color(current: ContainerColor) -> ContainerColor {
    let colors = [
        ContainerColor::Blue,
        ContainerColor::Turquoise,
        ContainerColor::Green,
        ContainerColor::Yellow,
        ContainerColor::Orange,
        ContainerColor::Red,
        ContainerColor::Pink,
        ContainerColor::Purple,
        ContainerColor::Toolbar,
    ];
    next_item(&colors, Some(&current))
        .copied()
        .unwrap_or(ContainerColor::Blue)
}

#[cfg(test)]
mod tests {
    use super::{host_rule, is_host_rule, next_color, next_item, same_site_rule};
    use crate::containers::ContainerColor;
    use crate::panel_layout::MoveRule;

    #[test]
    fn choice_cycles_pass_through_none_and_restart_at_the_first_item() {
        let ids = ["work", "home", "bank"];
        assert_eq!(next_item(&ids, None), Some(&"work"));
        assert_eq!(next_item(&ids, Some(&"work")), Some(&"home"));
        // The last choice cycles to "none" so the user can clear the setting.
        assert_eq!(next_item(&ids, Some(&"bank")), None);
        // A removed choice restarts the cycle.
        assert_eq!(next_item(&ids, Some(&"gone")), Some(&"work"));
        assert_eq!(next_item::<&str>(&[], None), None);
        // Colors never clear: the last one wraps to the first.
        assert_eq!(next_color(ContainerColor::Blue), ContainerColor::Turquoise);
        assert_eq!(next_color(ContainerColor::Purple), ContainerColor::Toolbar);
        assert_eq!(next_color(ContainerColor::Toolbar), ContainerColor::Blue);
    }

    const LEGACY: &str = r"/(?i)^https?://([^/@]*@)?([a-z0-9_-]+\.)*example\.com\.?[:/]/";

    fn matches(pattern: &str, url: &str) -> bool {
        let rule = MoveRule {
            url: pattern.into(),
            ..MoveRule::default()
        };
        rule.matches(url, None, true)
    }

    #[test]
    fn host_default_routes_symbol_subdomains_but_not_lookalike_hosts() {
        let rule = host_rule("example.com");
        for url in [
            "https://example.com/",
            "http://a~b.example.com/x",
            "https://x!y.z.example.com:8443/",
            "https://u:p@example.com./",
        ] {
            assert!(matches(&rule, url), "{url}");
        }
        for url in [
            "https://evilexample.com/",
            "https://example.com.evil.net/",
            "https://other.net/?q=example.com/",
        ] {
            assert!(!matches(&rule, url), "{url}");
        }
        assert!(!matches(LEGACY, "http://a~b.example.com/x"));
    }

    #[test]
    fn saved_legacy_host_defaults_stay_host_defaults() {
        let current = host_rule("example.com");
        assert!(is_host_rule(LEGACY, "example.com"));
        assert!(is_host_rule(&current, "example.com"));
        assert!(!is_host_rule(LEGACY, "other.com"));
        assert!(!is_host_rule("/example/", "example.com"));
        // Saving the default replaces a legacy default on another panel; a custom pattern does not.
        assert!(same_site_rule(LEGACY, &current, "example.com"));
        assert!(!same_site_rule(LEGACY, "/example/", "example.com"));
        assert!(same_site_rule("/example/", "/example/", "example.com"));
        assert!(!same_site_rule("/docs/", &current, "example.com"));
    }
}
