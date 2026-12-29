//! Panel editor, removal prompt, and runtime policy for editable tab panels.

#[cfg(feature = "panels")]
mod auxiliary;
#[cfg(feature = "panels")]
mod editor;
#[cfg(feature = "containers")]
mod identities;
#[cfg(not(feature = "panels"))]
mod panels_disabled;
#[cfg(feature = "panels")]
mod settings;
#[cfg(feature = "panels")]
mod settings_window;
#[cfg(feature = "panels")]
mod shortcuts;
#[cfg(feature = "panels")]
mod site_editor;

#[cfg(feature = "panels")]
pub(super) use settings::{PanelSettings, PanelSettingsTarget, is_panel_settings_url};

use std::cell::Ref;

use gpui_kit::*;

use super::Browser;
#[cfg(feature = "panels")]
use super::sidebar_search::Destination;
#[cfg(feature = "panels")]
use crate::browser_app;
use crate::containers::ContainerId;
use crate::engine::TabId;
use crate::panel_layout::Panel;
#[cfg(feature = "panels")]
use crate::panel_layout::PanelLayout;
#[cfg(feature = "containers")]
use crate::prefs::PANEL_CONTAINER_PREFS;
use crate::tabs::{PanelId, Placement};

#[cfg(feature = "panels")]
pub(super) enum PanelPopup {
    Edit(editor::Editor),
    Auxiliary(auxiliary::AuxiliaryEditor),
    Site(site_editor::SiteEditor),
    #[cfg(feature = "containers")]
    Identities(identities::IdentityPopup),
    Remove {
        panel: PanelId,
        error: Option<String>,
    },
}

#[cfg(feature = "panels")]
#[derive(Clone)]
enum EditTarget {
    Create(Vec<TabId>),
    #[cfg(feature = "bookmarks")]
    RestoreBookmarks(crate::bookmarks::BookmarkId),
    Existing,
}

impl Browser {
    pub(super) fn panel(&self, id: PanelId) -> Ref<'_, Panel> {
        Ref::map(self.prefs.borrow(), |prefs| {
            prefs.panel_layout().find(id).expect("registered panel")
        })
    }

    #[cfg(not(feature = "panels"))]
    pub(super) fn panel_ids(&self) -> Vec<PanelId> {
        vec![self.active_panel]
    }

    #[cfg(feature = "panels")]
    pub(super) fn panel_ids(&self) -> Vec<PanelId> {
        self.prefs
            .borrow()
            .panel_layout()
            .panels()
            .iter()
            .map(|panel| panel.id)
            .collect()
    }

    pub(super) fn panel_exists(&self, id: PanelId) -> bool {
        self.prefs.borrow().panel_layout().find(id).is_some()
    }

    pub(super) fn panel_default_container(&self, panel: PanelId) -> Option<ContainerId> {
        #[cfg(not(feature = "containers"))]
        {
            let _ = panel;
            None
        }
        #[cfg(feature = "containers")]
        {
            if self.private {
                return None;
            }
            let prefs = self.prefs.borrow();
            let spec = prefs.panel_layout().find(panel)?;
            let id = match PANEL_CONTAINER_PREFS.get(panel) {
                Some(name) => prefs.str(name),
                None => spec.default_container.as_deref()?,
            };
            if id.is_empty() {
                return None;
            }
            if self.containers.find(id).is_none() {
                log::warn!("panel {} names unknown default container {id:?}", spec.name);
                return None;
            }
            Some(id.to_owned())
        }
    }

    #[cfg(feature = "panels")]
    pub(super) fn route_tab_to_panel(
        &mut self,
        id: TabId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(destination) = self.routed_panel(id) else {
            return;
        };
        if !self.tree.move_single_tab_to_panel_end(id, destination) {
            return;
        }
        self.panel_tabs.retain(|_, tab| *tab != id);
        self.panel_tabs.insert(destination, id);
        let follow = id == self.active && self.prefs.borrow().bool("tabs.follow_automatic_move");
        if follow {
            let from = self.sidebar_destination();
            self.sidebar_view = super::SidebarView::Tabs;
            self.remember_panel(destination);
            self.active_panel = destination;
            self.sidebar_panel_changed(from, window, cx);
        }
        self.fill_empty_panels(window, cx);
        self.session_changed(cx);
        cx.notify();
    }

    #[cfg(feature = "panels")]
    fn routed_panel(&self, id: TabId) -> Option<PanelId> {
        let tab = self.tabs.get(&id)?;
        if self.tree.is_pinned(id) || tab.url.is_empty() || self.is_internal_tab(id) {
            return None;
        }
        let current = self.tree.panel(id)?;
        let top_level = self.tree.parent_tab(id).is_none();
        self.prefs
            .borrow()
            .route_tab(current, &tab.url, tab.container.as_deref(), top_level)
    }

    pub(in crate::browser) fn close_panel_duplicates(
        &mut self,
        ids: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let duplicates = self.find_panel_duplicates(ids);
        self.close_tabs_without_children(&duplicates, window, cx);
    }

    pub(super) fn find_panel_duplicates(&self, ids: &[TabId]) -> Vec<TabId> {
        let mut seen = std::collections::HashSet::new();
        ids.iter()
            .copied()
            .filter(|id| {
                self.tabs
                    .get(id)
                    .is_some_and(|tab| !seen.insert(tab.url.as_str()))
            })
            .collect()
    }

    #[cfg(feature = "panels")]
    pub(super) fn drop_tab_on_panel(
        &mut self,
        tab: TabId,
        panel: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        #[cfg(feature = "containers")]
        let from = self.tree.panel(tab);
        self.move_tab_to_panel(tab, panel, window, cx);
        #[cfg(feature = "containers")]
        if from != Some(panel) {
            let branch = self.tree.branch(tab);
            self.apply_drop_container(&branch, panel, window, cx);
        }
    }

    pub(super) fn drop_branches_at_row(
        &mut self,
        roots: &[TabId],
        target: crate::tabs::Drop,
        #[cfg(feature = "containers")] window: &mut Window,
        #[cfg(not(feature = "containers"))] _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let branch: Vec<_> = roots.iter().flat_map(|&id| self.tree.branch(id)).collect();
        let invalid = target
            .parent
            .into_iter()
            .chain(target.before)
            .any(|id| branch.contains(&id));
        if invalid {
            return;
        }
        self.tree.move_branch_set(roots, target);
        self.refresh_idle_sleep_tabs(roots.iter().copied(), cx);
        #[cfg(feature = "containers")]
        self.apply_drop_container(&branch, target.panel, window, cx);
    }

    #[cfg(feature = "containers")]
    fn apply_drop_container(
        &mut self,
        branch: &[TabId],
        panel: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(container) = self.panel(panel).drop_container.clone() else {
            return;
        };
        let destination = (!container.is_empty()).then_some(container);
        if destination
            .as_deref()
            .is_some_and(|id| self.containers.find(id).is_none())
        {
            return;
        }
        let changed: Vec<_> = branch
            .iter()
            .copied()
            .filter(|id| self.tabs[id].container != destination)
            .collect();
        self.reopen_menu_tabs(&changed, destination, window, cx);
    }

    pub(super) fn fill_empty_panels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for panel in self.panel_ids() {
            if self.panel(panel).no_empty && self.tree.count(panel) == 0 {
                self.create_web_tab(panel, Placement::PanelStart, window, cx);
            }
        }
    }

    #[cfg(feature = "panels")]
    pub(super) fn create_panel_popup(
        &mut self,
        tabs: Vec<TabId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = Panel {
            name: self.next_panel_name(),
            ..Panel::default()
        };
        self.open_panel_editor(EditTarget::Create(tabs), panel, window, cx);
    }

    #[cfg(feature = "panels")]
    fn next_panel_name(&self) -> String {
        let prefs = self.prefs.borrow();
        let panels = prefs.panel_layout().panels();
        unused_panel_name(panels.iter().map(|panel| panel.name.as_str()))
    }

    #[cfg(feature = "bookmarks")]
    #[cfg(feature = "panels")]
    pub(super) fn create_tab_panel_from_bookmarks_popup(
        &mut self,
        panel: Panel,
        root: crate::bookmarks::BookmarkId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_panel_editor(EditTarget::RestoreBookmarks(root), panel, window, cx);
    }

    #[cfg(feature = "panels")]
    pub(super) fn edit_panel_popup(
        &mut self,
        id: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = self.panel_edit_draft(id);
        self.open_panel_editor(EditTarget::Existing, panel, window, cx);
    }

    #[cfg(feature = "panels")]
    fn panel_edit_draft(&self, id: PanelId) -> Panel {
        let mut panel = self.panel(id).clone();
        panel.default_container = self.panel_default_container(id);
        panel
    }

    #[cfg(feature = "panels")]
    pub(super) fn remove_panel_popup(
        &mut self,
        panel: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.hidden_panels_open = false;
        self.panel_popup = Some(PanelPopup::Remove { panel, error: None });
        self.focus_content(window, cx);
        cx.notify();
    }

    #[cfg(feature = "panels")]
    pub(super) fn close_panel_popup(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.panel_popup.take().is_none() {
            return false;
        }
        self.focus_content(window, cx);
        cx.notify();
        true
    }

    #[cfg(feature = "panels")]
    fn panel_layout(&self) -> PanelLayout {
        self.prefs.borrow().panel_layout().clone()
    }

    #[cfg(feature = "panels")]
    fn persist_panel_edit(
        &mut self,
        target: EditTarget,
        panel: Panel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        match target {
            EditTarget::Create(tabs) => {
                let mut layout = self.panel_layout();
                let id = layout.insert(panel);
                self.prefs.borrow_mut().save_panel_layout(layout)?;
                self.finish_panel_creation(id, &tabs, window, cx);
            }
            #[cfg(feature = "bookmarks")]
            EditTarget::RestoreBookmarks(root) => {
                self.create_tabs_from_bookmark_folder(panel, root, window, cx)
                    .map_err(|error| error.to_string())?;
            }
            EditTarget::Existing => self.prefs.borrow_mut().save_panel_definition(panel)?,
        }
        let settings_window = window.window_handle().window_id();
        if settings_window == self.window_controls.id {
            self.fill_empty_panels(window, cx);
        }
        browser_app::update_other_windows(settings_window, cx, |browser, window, cx| {
            browser.fill_empty_panels(window, cx);
            cx.notify();
        });
        Ok(())
    }

    #[cfg(feature = "panels")]
    fn finish_panel_creation(
        &mut self,
        panel: PanelId,
        tabs: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if tabs.is_empty() {
            self.select_panel(panel, window, cx);
            self.open_tab(panel, Placement::PanelStart, None, window, cx);
            return;
        }
        let items = self.tree.command_move_ids(tabs);
        let local_pins = self.prefs.borrow().str("tabs.pinned_position") == "panel";
        let moved = self
            .tree
            .move_numbered_command_tabs(&items, panel, local_pins);
        self.refresh_idle_sleep_tabs(moved, cx);
        self.select_panel(panel, window, cx);
    }

    #[cfg(feature = "panels")]
    pub(super) fn remove_panel(
        &mut self,
        panel: PanelId,
        move_to: Option<PanelId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if !self.prefs.borrow().panel_layout().can_remove(panel) {
            return Err("The Agent panel and the last tab panel cannot be removed.".into());
        }
        let mut layout = self.panel_layout();
        layout.remove(panel);
        self.remove_panel_with_layout(panel, move_to, layout, window, cx)
    }

    #[cfg(feature = "panels")]
    pub(super) fn remove_panel_with_layout(
        &mut self,
        panel: PanelId,
        move_to: Option<PanelId>,
        layout: PanelLayout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        let replacement = self
            .panel_ids()
            .into_iter()
            .find(|&id| id != panel)
            .ok_or("The last tab panel cannot be removed.")?;
        let next = move_to.unwrap_or(replacement);
        let tabs = self.tree.panel_tab_ids(panel, true);
        if move_to.is_none() && tabs.len() == self.tabs.len() {
            self.create_web_tab(next, Placement::PanelStart, window, cx)
                .ok_or("Could not open a tab in the remaining panel.")?;
        }
        self.prefs.borrow_mut().save_panel_layout(layout)?;
        if self.sidebar_destination() == Destination::Tabs(panel) {
            self.clear_sidebar_search(window, cx);
        }
        self.finish_panel_removal(panel, move_to, next, &tabs, window, cx);
        browser_app::update_other_windows(
            self.window_controls.id,
            cx,
            move |browser, window, cx| {
                browser.relocate_removed_panel(panel, next, window, cx);
            },
        );
        self.session_changed(cx);
        Ok(())
    }

    #[cfg(feature = "panels")]
    fn finish_panel_removal(
        &mut self,
        panel: PanelId,
        move_to: Option<PanelId>,
        next: PanelId,
        tabs: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let select_next = self.active_panel == panel;
        if select_next {
            self.active_panel = next;
        }
        self.forget_removed_panel(panel);
        match move_to {
            Some(to) => self.tree.transfer_panel_tabs(panel, to),
            None => self.close_tabs_for_removed_panel(tabs, window, cx),
        }
        if select_next {
            self.select_panel(next, window, cx);
        }
    }

    #[cfg(feature = "panels")]
    fn relocate_removed_panel(
        &mut self,
        panel: PanelId,
        next: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from = self.sidebar_destination();
        self.tree.transfer_panel_tabs(panel, next);
        if self.active_panel == panel {
            self.remember_panel(next);
            self.selection.clear();
            self.active_panel = next;
        }
        self.forget_removed_panel(panel);
        self.close_tab_menu(cx);
        if matches!(self.panel_popup, Some(PanelPopup::Remove { panel: id, .. }) if id == panel) {
            self.close_panel_popup(window, cx);
        }
        self.sidebar_panel_changed(from, window, cx);
        cx.notify();
    }

    /// A restored layout can lack the panels that this window shows.
    #[cfg(feature = "panels")]
    pub(super) fn leave_missing_panels(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let shown = self
            .tree
            .ordered_ids()
            .filter(|&id| !self.tree.is_pinned(id));
        let mut missing: Vec<_> = shown.filter_map(|id| self.tree.panel(id)).collect();
        missing.push(self.active_panel);
        missing.sort_unstable();
        missing.dedup();
        missing.retain(|&panel| !self.panel_exists(panel));
        let next = self.panel_ids()[0];
        for panel in missing {
            self.relocate_removed_panel(panel, next, window, cx);
        }
    }

    #[cfg(feature = "panels")]
    fn forget_removed_panel(&mut self, panel: PanelId) {
        self.panel_tabs.remove(&panel);
        self.manually_hidden_panels.remove(&panel);
        self.forget_panel_commands(panel);
    }
}

/// The first "Tabs N" name (N from 1) that no existing panel uses.
#[cfg(feature = "panels")]
fn unused_panel_name<'a>(names: impl Iterator<Item = &'a str> + Clone) -> String {
    (1..)
        .map(|index| format!("Tabs {index}"))
        .find(|name| names.clone().all(|existing| existing != name))
        .expect("an unused name exists")
}

#[cfg(all(test, feature = "panels"))]
mod tests {
    use super::unused_panel_name;

    #[test]
    fn new_panels_take_the_first_unused_tabs_number() {
        let name = |names: &[&str]| unused_panel_name(names.iter().copied());
        assert_eq!(name(&[]), "Tabs 1");
        assert_eq!(name(&["Work", "Tabs 1", "Tabs 3"]), "Tabs 2");
        assert_eq!(name(&["Tabs 2", "Tabs 1"]), "Tabs 3");
        assert_eq!(name(&["tabs 1"]), "Tabs 1");
    }
}
