use std::collections::{HashMap, hash_map::Entry};
use std::path::{Path, PathBuf};
use std::time::Instant;

use gpui_kit::{Context, Window};

use super::{Browser, GROUP_URL, TabState, ViewLifecycle};
use crate::browser_app;
#[cfg(feature = "containers")]
use crate::containers::ContainerId;
use crate::containers::Containers;
use crate::engine::{Engine, TabId};
use crate::session::{self, PanelSession, TabSession, WindowSession, session_panel_key};
use crate::tabs::{PanelId, SessionNode, TabTree};

type PinnedGroups = HashMap<(TabId, PanelId), TabId>;

struct RestoredTabs {
    states: HashMap<TabId, TabState>,
    tree: TabTree,
    links: PinnedGroups,
}

struct RestorePanelIds {
    by_key: HashMap<String, PanelId>,
    active: PanelId,
}

impl RestorePanelIds {
    fn new(ids: Vec<PanelId>, active_key: &str) -> Self {
        let first = ids[0];
        let by_key: HashMap<_, _> = ids
            .into_iter()
            .map(|id| (session_panel_key(id), id))
            .collect();
        let active = by_key.get(active_key).copied().unwrap_or(first);
        Self { by_key, active }
    }

    fn tab_panel(&self, key: &str) -> PanelId {
        self.by_key.get(key).copied().unwrap_or(self.active)
    }
}

impl Browser {
    pub(super) fn session_changed(&self, cx: &mut Context<Self>) {
        if !self.private {
            browser_app::schedule_session_write(cx);
        }
    }

    pub fn session_snapshot(&self) -> WindowSession {
        let linked_pins = linked_pins_by_group(&self.pinned_groups);
        let agent = self.agent_panel();
        WindowSession {
            active_panel: session_panel_key(self.active_panel),
            active_tab: self.tabs.contains_key(&self.active).then_some(self.active),
            panels: self
                .panel_ids()
                .into_iter()
                .map(|panel| self.snapshot_panel(panel))
                .collect(),
            tabs: self
                .tree
                .session_nodes()
                .map(|node| {
                    let linked_pin = linked_pins.get(&node.id).copied();
                    self.snapshot_tab(node, linked_pin, agent)
                })
                .collect(),
        }
    }

    fn snapshot_panel(&self, panel: PanelId) -> PanelSession {
        let active_tab =
            snapshot_panel_active_tab(&self.tree, panel, self.panel_tabs.get(&panel).copied());
        PanelSession {
            id: session_panel_key(panel),
            active_tab,
            hidden: self.manually_hidden_panels.contains(&panel),
        }
    }

    fn snapshot_tab(
        &self,
        node: SessionNode,
        linked_pin: Option<TabId>,
        agent: Option<PanelId>,
    ) -> TabSession {
        let tab = &self.tabs[&node.id];
        TabSession {
            id: node.id,
            panel: session_panel_key(node.panel),
            parent: node.parent,
            pinned: node.pinned,
            folded: node.folded,
            keep_loaded: tab.keep_loaded,
            linked_pin,
            container: tab.container.clone(),
            custom_title: tab.custom_title.as_ref().map(ToString::to_string),
            color: tab.color,
            url: tab.url.clone(),
            title: tab.title.to_string(),
            favicon_key: tab.cached_favicon.as_deref().and_then(favicon_key),
            history: if Some(node.panel) == agent {
                None
            } else {
                tab.session_history.clone()
            },
            cli_owner: tab.cli_owner.clone(),
            session_storage: tab.session_storage.clone(),
        }
    }

    pub(super) fn restore_window(
        &mut self,
        saved: WindowSession,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let started = Instant::now();
        let ids = allocate_restored_ids(&self.engine, &saved.tabs);
        #[cfg(feature = "panels")]
        let panels = RestorePanelIds::new(self.panel_ids(), &saved.active_panel);
        #[cfg(not(feature = "panels"))]
        let panels = RestorePanelIds::new(vec![self.active_panel], &saved.active_panel);
        self.active_panel = panels.active;
        let restored = self.decode_restored_tabs(saved.tabs, &ids, &panels);
        self.tabs = restored.states;
        self.tree = restored.tree;
        self.pinned_groups = restored.links;
        self.apply_tree_limit();
        self.restore_panels(saved.panels, &ids, &panels);
        let active = saved.active_tab.and_then(|id| ids.get(&id).copied());
        let active = active.or_else(|| self.panel_tabs.get(&self.active_panel).copied());
        let active = active.or_else(|| self.tree.session_nodes().next().map(|node| node.id));
        if let Some(id) = active {
            self.select_restored_tab(id, window, cx);
        }
        log::debug!(
            "restored {} tab rows in {:?}",
            self.tabs.len(),
            started.elapsed()
        );
    }

    fn select_restored_tab(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.active = id;
        self.refresh_certificates_page(cx);
        self.remember_activation(id);
        self.update_tab(id, |tab| tab.accessed = Some(Instant::now()));
        self.sync_toolbar(id, window, cx);
        let browser = cx.weak_entity();
        // Present the sidebar before creating a native page surface.
        window.on_next_frame(move |window, _| {
            window.on_next_frame(move |window, cx| {
                if let Some(browser) = browser.upgrade() {
                    browser.update(cx, |this, cx| {
                        this.wake_restored_active(id, window, cx);
                        this.wake_restored_background_tabs(window, cx);
                    });
                }
            });
        });
    }

    fn wake_restored_active(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if self.active != id || !self.is_unloaded(id) {
            return;
        }
        self.wake_tab(id, window, cx);
        let covered = self.covers_page_surface(id);
        self.page
            .update(cx, |page, cx| page.activate(id, covered, cx));
        self.focus_content(window, cx);
        cx.notify();
    }

    fn wake_restored_background_tabs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for id in restored_background_wake_targets(&self.tabs, self.active) {
            self.wake_tab(id, window, cx);
        }
        cx.notify();
    }

    fn decode_restored_tabs(
        &self,
        tabs: Vec<TabSession>,
        ids: &HashMap<TabId, TabId>,
        panels: &RestorePanelIds,
    ) -> RestoredTabs {
        let mut states = HashMap::with_capacity(tabs.len());
        let mut nodes = Vec::with_capacity(tabs.len());
        let mut links = Vec::new();
        let agent = self.agent_panel();
        for mut saved in tabs {
            let id = ids[&saved.id];
            let Entry::Vacant(slot) = states.entry(id) else {
                continue;
            };
            let panel = panels.tab_panel(&saved.panel);
            if Some(panel) == agent {
                saved.history = None;
                let container = self.panel_default_container(panel);
                if saved.container != container {
                    saved.container = container;
                    saved.session_storage = None;
                }
            }
            nodes.push(restored_node(&saved, ids, id, panel));
            if saved.url == GROUP_URL
                && let Some(pin) = saved.linked_pin
            {
                links.push((pin, saved.id));
            }
            slot.insert(restore_tab(saved, &self.containers, &self.session_path));
        }
        let tree = TabTree::from_session(nodes);
        let links = restore_pinned_group_links(&tree, ids, links);
        RestoredTabs {
            states,
            tree,
            links,
        }
    }

    fn restore_panels(
        &mut self,
        panels: Vec<PanelSession>,
        ids: &HashMap<TabId, TabId>,
        panel_ids: &RestorePanelIds,
    ) {
        for saved in panels {
            let Some(&panel) = panel_ids.by_key.get(&saved.id) else {
                continue;
            };
            if saved.hidden {
                self.manually_hidden_panels.insert(panel);
            }
            let active = saved.active_tab.and_then(|id| ids.get(&id).copied());
            if let Some(id) =
                active.filter(|&id| self.tree.panel(id) == Some(panel) && !self.tree.is_pinned(id))
            {
                self.panel_tabs.insert(panel, id);
            }
        }
    }

    pub(super) fn update_session_history(
        &mut self,
        id: TabId,
        url: &str,
        history: String,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get_mut(&id).filter(|tab| tab.url == url) else {
            return;
        };
        if tab.session_history.as_ref() != Some(&history) {
            tab.session_history = Some(history);
            self.session_changed(cx);
        }
    }

    pub(super) fn update_session_storage(
        &mut self,
        id: TabId,
        json: String,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get_mut(&id) else {
            return;
        };
        if tab.session_storage.as_ref() != Some(&json) {
            tab.session_storage = Some(json);
            self.session_changed(cx);
        }
    }

    #[cfg(feature = "containers")]
    pub(super) fn update_session_container(
        &mut self,
        id: TabId,
        container: Option<ContainerId>,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self
            .tabs
            .get_mut(&id)
            .filter(|tab| tab.container != container)
        else {
            return;
        };
        tab.container = container;
        tab.session_history = None;
        tab.session_storage = None;
        self.session_changed(cx);
    }

    pub(super) fn cache_session_icon(&self, tab: TabId, png: Option<&[u8]>) -> Option<PathBuf> {
        let png = png?;
        let cache_enabled = !self.private && self.prefs.borrow().bool("session.restore");
        if !cache_enabled || !self.tabs.contains_key(&tab) {
            return None;
        }
        match session::cache_favicon(&self.session_path, png) {
            Ok(key) => session::favicon_path(&self.session_path, &key),
            Err(error) => {
                log::error!("cache tab {tab} favicon: {error:#}");
                None
            }
        }
    }
}

fn restored_background_wake_targets(tabs: &HashMap<TabId, TabState>, active: TabId) -> Vec<TabId> {
    tabs.iter()
        .filter(|(id, _)| **id != active)
        .filter(|(_, tab)| tab.keep_loaded && tab.view == ViewLifecycle::Unloaded)
        .map(|(&id, _)| id)
        .collect()
}

fn allocate_restored_ids(engine: &Engine, tabs: &[TabSession]) -> HashMap<TabId, TabId> {
    let mut ids = HashMap::with_capacity(tabs.len());
    for tab in tabs {
        ids.entry(tab.id)
            .or_insert_with(|| engine.allocate_tab_id());
    }
    ids
}

fn restored_node(
    saved: &TabSession,
    ids: &HashMap<TabId, TabId>,
    id: TabId,
    panel: PanelId,
) -> SessionNode {
    SessionNode {
        id,
        panel,
        parent: saved.parent.and_then(|parent| ids.get(&parent).copied()),
        pinned: saved.pinned,
        folded: saved.folded,
    }
}

fn linked_pins_by_group(links: &PinnedGroups) -> HashMap<TabId, TabId> {
    let mut by_group = HashMap::with_capacity(links.len());
    for (&(pin, _), &group) in links {
        // Preserve the first matching pin in the original map's iteration order.
        by_group.entry(group).or_insert(pin);
    }
    by_group
}

fn restore_pinned_group_links(
    tree: &TabTree,
    ids: &HashMap<TabId, TabId>,
    saved_links: Vec<(TabId, TabId)>,
) -> HashMap<(TabId, PanelId), TabId> {
    // Small batches need only a few lookups; larger batches benefit from one tree index.
    const INDEX_LINK_THRESHOLD: usize = 32;
    let indexed = (saved_links.len() > INDEX_LINK_THRESHOLD).then(|| {
        tree.session_nodes()
            .map(|node| (node.id, (node.panel, node.pinned)))
            .collect::<HashMap<_, _>>()
    });
    let lookup = |id| match &indexed {
        Some(nodes) => nodes.get(&id).copied(),
        None => tree
            .session_nodes()
            .find(|node| node.id == id)
            .map(|node| (node.panel, node.pinned)),
    };
    saved_links
        .into_iter()
        .filter_map(|(saved_pin, saved_group)| {
            let (&pin, &group) = (ids.get(&saved_pin)?, ids.get(&saved_group)?);
            let (panel, group_pinned) = lookup(group)?;
            let (_, pin_pinned) = lookup(pin)?;
            (pin_pinned && !group_pinned).then_some(((pin, panel), group))
        })
        .collect()
}

fn restore_tab(mut saved: TabSession, containers: &Containers, path: &Path) -> TabState {
    if let Some(id) = saved
        .container
        .as_deref()
        .filter(|id| containers.find(id).is_none())
    {
        log::warn!("saved tab {}: container {id:?} no longer exists", saved.id);
        saved.container = None;
        saved.history = None;
        saved.session_storage = None;
    }
    let cached_favicon = saved
        .favicon_key
        .as_deref()
        .and_then(|key| session::favicon_path(path, key));
    TabState {
        title: saved.title.into(),
        custom_title: saved.custom_title.map(Into::into),
        container: saved.container,
        color: saved.color,
        keep_loaded: saved.keep_loaded,
        url: saved.url,
        cached_favicon,
        session_history: saved.history,
        cli_owner: saved.cli_owner,
        session_storage: saved.session_storage,
        view: ViewLifecycle::Unloaded,
        ..TabState::default()
    }
}

fn favicon_key(path: &Path) -> Option<String> {
    path.file_stem()?.to_str().map(str::to_owned)
}

fn snapshot_panel_active_tab(
    tree: &TabTree,
    panel: PanelId,
    selected: Option<TabId>,
) -> Option<TabId> {
    selected
        .filter(|&id| tree.panel(id) == Some(panel) && !tree.is_pinned(id))
        .or_else(|| tree.iter_panel_tab_ids(panel, false).next())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::Path;

    use super::{
        Containers, RestorePanelIds, TabSession, ViewLifecycle, favicon_key, linked_pins_by_group,
        restore_pinned_group_links, restore_tab, restored_background_wake_targets, restored_node,
        session_panel_key, snapshot_panel_active_tab,
    };
    use crate::tabs::{Placement, TabTree};

    #[test]
    fn snapshot_panel_keeps_selected_tabs_or_uses_first_unpinned_row() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelStart);
        tree.insert(2, 0, Placement::LastChildOf(1));
        tree.insert(3, 0, Placement::PanelEnd);
        tree.insert(4, 1, Placement::PanelEnd);
        tree.insert(5, 0, Placement::PanelEnd);
        tree.set_pinned(5, true);
        tree.fold(1);
        for flat in [false, true] {
            tree.set_flat(flat);
            for selected in [None, Some(4), Some(5), Some(999)] {
                assert_eq!(snapshot_panel_active_tab(&tree, 0, selected), Some(1));
            }
            assert_eq!(snapshot_panel_active_tab(&tree, 0, Some(2)), Some(2));
            assert_eq!(snapshot_panel_active_tab(&tree, 0, Some(3)), Some(3));
            assert_eq!(snapshot_panel_active_tab(&tree, 1, None), Some(4));
            assert_eq!(snapshot_panel_active_tab(&tree, 2, None), None);
        }
    }

    #[test]
    fn restores_keep_loaded_flags_and_wakes_only_marked_unloaded_background_tabs() {
        let containers = Containers::default();
        let saved = |keep_loaded| TabSession {
            url: "https://example.test/article".into(),
            keep_loaded,
            ..TabSession::default()
        };
        let restore =
            |keep_loaded| restore_tab(saved(keep_loaded), &containers, Path::new("session.json"));
        let mut already_live = restore(true);
        already_live.view = ViewLifecycle::Live;
        let tabs = HashMap::from([
            (1, restore(true)),
            (2, restore(false)),
            (3, restore(true)),
            (4, already_live),
        ]);
        assert!(tabs[&1].keep_loaded);
        assert!(!tabs[&2].keep_loaded);
        assert_eq!(restored_background_wake_targets(&tabs, 1), [3]);
    }

    #[cfg(feature = "containers")]
    #[test]
    fn restored_tab_keeps_history_only_if_its_named_container_still_exists() {
        let containers = Containers::parse(
            r#"
[[container]]
id = "work"
name = "Work"
color = "blue"
icon = "briefcase"
"#,
        )
        .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        let saved = TabSession {
            id: 17,
            container: Some("work".into()),
            url: "https://example.test/report".into(),
            history: Some("AQIDBA==".into()),
            ..TabSession::default()
        };

        let existing = restore_tab(saved.clone(), &containers, &path);
        assert_eq!(existing.container.as_deref(), Some("work"));
        assert_eq!(existing.session_history.as_deref(), Some("AQIDBA=="));

        let custom = restore_tab(
            TabSession {
                custom_title: Some("Reading".into()),
                color: Some(0x123456),
                ..saved.clone()
            },
            &containers,
            &path,
        );
        assert_eq!(custom.custom_title.as_deref(), Some("Reading"));
        assert_eq!(custom.color, Some(0x123456));

        let removed = restore_tab(saved, &Containers::default(), &path);
        assert_eq!(removed.container, None);
        assert_eq!(removed.session_history, None);
        assert_eq!(removed.url, "https://example.test/report");
    }

    #[test]
    fn cached_favicon_and_title_survive_a_save_and_restore() {
        let path = Path::new("/profile/session.json");
        let cached = crate::session::favicon_path(path, &"ab".repeat(32)).unwrap();
        let saved = TabSession {
            title: "Report".into(),
            favicon_key: favicon_key(&cached),
            ..TabSession::default()
        };
        let restored = restore_tab(saved, &Containers::default(), path);
        assert_eq!(restored.cached_favicon, Some(cached));
        assert_eq!(restored.title.as_ref(), "Report");
    }

    #[test]
    fn restored_nodes_use_new_parent_ids_and_drop_missing_parents() {
        let ids = HashMap::from([(5, 50), (6, 60)]);
        let saved = |parent| TabSession {
            id: 6,
            parent,
            pinned: true,
            folded: true,
            ..TabSession::default()
        };
        let node = restored_node(&saved(Some(5)), &ids, 60, 3);
        assert_eq!((node.id, node.panel, node.parent), (60, 3, Some(50)));
        assert!(node.pinned && node.folded);
        assert_eq!(restored_node(&saved(Some(9)), &ids, 60, 3).parent, None);
    }

    #[test]
    fn snapshot_pin_index_preserves_first_matching_pin_and_absent_groups() {
        let links = HashMap::from([((1, 3), 10), ((2, 3), 10), ((1, 4), 11), ((3, 4), 12)]);
        let index = linked_pins_by_group(&links);
        assert_eq!(index.get(&11), Some(&1));
        assert_eq!(index.get(&12), Some(&3));
        assert_eq!(index.get(&13), None);
        let first = links
            .iter()
            .find_map(|(&(pin, _), &group)| (group == 10).then_some(pin));
        assert_eq!(index.get(&10).copied(), first);
        assert!(linked_pins_by_group(&HashMap::new()).is_empty());
    }

    #[test]
    fn restores_group_links_with_the_new_ids_and_group_panel() {
        let mut tree = TabTree::new();
        tree.insert(40, 7, Placement::PanelStart);
        tree.set_pinned(40, true);
        tree.insert(41, 12, Placement::PanelEnd);
        tree.insert(42, 13, Placement::PanelEnd);
        tree.insert(43, 14, Placement::PanelStart);
        tree.set_pinned(43, true);
        tree.insert(44, 13, Placement::PanelEnd);
        let ids = HashMap::from([(1, 40), (2, 41), (3, 42), (4, 43), (5, 44)]);
        let saved = vec![(1, 2), (1, 5), (1, 4), (3, 2), (6, 3)];
        assert_eq!(
            restore_pinned_group_links(&tree, &ids, saved),
            HashMap::from([((40, 12), 41), ((40, 13), 44)])
        );
    }

    #[test]
    fn restoring_many_group_links_preserves_panel_keys_and_later_duplicate_links() {
        let mut tree = TabTree::new();
        let mut ids = HashMap::new();
        let mut links = Vec::new();
        let mut expected = HashMap::new();
        for saved_pin in 1..=40 {
            let pin = saved_pin + 1000;
            let saved_group = saved_pin + 100;
            let group = saved_group + 1000;
            tree.insert(pin, 0, Placement::PanelEnd);
            tree.set_pinned(pin, true);
            tree.insert(group, 3, Placement::PanelEnd);
            ids.insert(saved_pin, pin);
            ids.insert(saved_group, group);
            links.push((saved_pin, saved_group));
            expected.insert((pin, 3), group);
        }
        // A later group in the same panel replaces the link for that pin.
        links.extend([(1, 102), (101, 103), (2, 1), (999, 103)]);
        ids.insert(999, 9999); // An ID mapping alone does not prove the tab exists.
        expected.insert((1001, 3), 1102);
        assert_eq!(restore_pinned_group_links(&tree, &ids, links), expected);
    }

    #[test]
    fn session_panel_ids_survive_reordering_and_never_restore_into_a_deleted_panel() {
        assert_eq!(session_panel_key(0), "tabs");
        assert_eq!(session_panel_key(1), "reddit");
        let saved = session_panel_key(17);
        let reordered = RestorePanelIds::new(vec![2, 1, 17], &saved);
        assert_eq!(reordered.active, 17);
        assert_eq!(reordered.tab_panel("reddit"), 1);
        let removed = RestorePanelIds::new(vec![2, 1], &saved);
        assert_eq!(removed.active, 2);
        assert_eq!(removed.tab_panel(&saved), 2);
    }

    #[test]
    #[cfg(not(feature = "panels"))]
    fn agent_build_restore_remaps_every_saved_panel_into_the_active_panel_in_order() {
        // With panels off, restore passes only the active panel id, so tabs
        // saved under any other panel key fall back to it (none are lost).
        let active = 0;
        let panels = RestorePanelIds::new(vec![active], "reddit");
        assert_eq!(panels.active, active);
        let saved_keys = ["tabs", "reddit", "youtube", "globalcomix", "panel-17"];
        let landed: Vec<_> = saved_keys.iter().map(|key| panels.tab_panel(key)).collect();
        assert_eq!(landed, vec![active; saved_keys.len()]);
    }
}
