use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use anyhow::{Context as _, Result, anyhow, ensure};
use gpui_kit::{App, WindowId};

use crate::browser_app::{BrowserApp, BrowserWindow, StartWindow, open_browser_window, windows};
use crate::containers::Containers;
use crate::engine::{Command, container_storage_exists};
use crate::panel_layout::PanelLayout;
use crate::session::{PanelSession, TabSession, WindowSession, session_panel_key};
use crate::snapshots::{Identity, Snapshot, TabKey, select_tabs};
use crate::tabs::PanelId;

#[derive(Clone, Copy)]
pub(super) enum Destination {
    NewWindow,
    PrivateWindow,
    SourcePanel,
}

pub(super) fn open_windows(
    snapshot: &Snapshot,
    index: Option<usize>,
    private: bool,
    cx: &mut App,
) -> Result<()> {
    let destinations = window_destinations(snapshot, index, private)?;
    let normal = destinations.iter().filter(|(_, private)| !private);
    let tabs = normal.clone().flat_map(|(window, _)| &window.tabs);
    let (draft, containers) = plan_containers(snapshot, tabs, normal.count() == 0, cx)?;
    let (layout, panels) =
        plan_panels(&snapshot.panels, &containers, snapshot.sidebery_import, cx)?;
    publish_restore_config(draft, Some(layout), cx)?;
    let private_containers = HashMap::new();
    for (saved, private) in destinations {
        let mut window = saved.clone();
        let ids = if private {
            &private_containers
        } else {
            &containers
        };
        remap_window(&mut window, &panels, ids);
        if let Some(first) = window.tabs.first() {
            window.active_tab = Some(first.id);
            window.active_panel.clone_from(&first.panel);
        }
        open_window(window, private, cx)?;
    }
    Ok(())
}

fn window_destinations(
    snapshot: &Snapshot,
    index: Option<usize>,
    private: bool,
) -> Result<Vec<(&WindowSession, bool)>> {
    if let Some(index) = index {
        let window = snapshot
            .windows
            .get(index)
            .context("Snapshot window no longer exists")?;
        return Ok(vec![(window, private)]);
    }
    Ok(snapshot
        .windows
        .iter()
        .enumerate()
        .map(|(index, window)| (window, private || snapshot.private_windows.contains(&index)))
        .collect())
}

pub(super) fn open_panel(
    snapshot: &Snapshot,
    index: usize,
    key: &str,
    source: WindowId,
    cx: &mut App,
) -> Result<()> {
    let target = source_window(source, cx)?;
    let window = snapshot
        .windows
        .get(index)
        .context("Snapshot window no longer exists")?;
    let mut tabs: Vec<_> = window
        .tabs
        .iter()
        .filter(|tab| tab.panel == key)
        .cloned()
        .collect();
    ensure!(!tabs.is_empty(), "No tabs in this panel");
    let (draft, containers) = plan_containers(snapshot, tabs.iter(), target.is_private(), cx)?;
    remap_tab_containers(&mut tabs, &containers);
    let saved = snapshot
        .panels
        .iter()
        .find(|panel| session_panel_key(panel.id) == key);
    let (layout, panel) = match saved {
        Some(panel) => {
            let (layout, panels) = plan_panels(
                std::slice::from_ref(panel),
                &containers,
                snapshot.sidebery_import,
                cx,
            )?;
            (Some(layout), panels.get(key).copied())
        }
        None => (None, None),
    };
    publish_restore_config(draft, layout, cx)?;
    append_tabs(target, tabs, panel, cx)
}

pub(super) fn open_selected(
    snapshot: &Snapshot,
    selected: &HashSet<TabKey>,
    destination: Destination,
    source: WindowId,
    cx: &mut App,
) -> Result<()> {
    let mut tabs = select_tabs(&snapshot.windows, selected);
    ensure!(!tabs.is_empty(), "Select at least one tab");
    let target = matches!(destination, Destination::SourcePanel)
        .then(|| source_window(source, cx))
        .transpose()?;
    let private = matches!(destination, Destination::PrivateWindow)
        || target.as_ref().is_some_and(BrowserWindow::is_private);
    let (draft, containers) = plan_containers(snapshot, tabs.iter(), private, cx)?;
    remap_tab_containers(&mut tabs, &containers);
    publish_restore_config(draft, None, cx)?;
    if let Some(target) = target {
        return append_tabs(target, tabs, None, cx);
    }
    open_window(single_panel_window(tabs, cx), private, cx)
}

fn open_window(saved: WindowSession, private: bool, cx: &mut App) -> Result<()> {
    let start = if private {
        StartWindow::RestorePrivate(saved)
    } else {
        StartWindow::Restore(saved)
    };
    open_browser_window(start, cx)?;
    Ok(())
}

fn source_window(source: WindowId, cx: &App) -> Result<BrowserWindow> {
    windows(cx)
        .into_iter()
        .find(|window| window.id() == source)
        .context("The browser window that opened this viewer is closed")
}

fn append_tabs(
    target: BrowserWindow,
    tabs: Vec<TabSession>,
    panel: Option<PanelId>,
    cx: &mut App,
) -> Result<()> {
    target.update(cx, |browser, window, cx| {
        browser.append_snapshot_tabs(tabs, panel, window, cx);
        window.activate_window();
    })
}

fn single_panel_window(mut tabs: Vec<TabSession>, cx: &App) -> WindowSession {
    let first = cx
        .global::<BrowserApp>()
        .profile
        .prefs
        .borrow()
        .panel_layout()
        .panels()[0]
        .id;
    let key = session_panel_key(first);
    let active = tabs.first().map(|tab| tab.id);
    for tab in &mut tabs {
        tab.panel.clone_from(&key);
    }
    WindowSession {
        active_panel: key.clone(),
        active_tab: active,
        panels: vec![PanelSession {
            id: key,
            active_tab: active,
            hidden: false,
        }],
        tabs,
    }
}

fn remap_window(
    window: &mut WindowSession,
    panels: &HashMap<String, PanelId>,
    containers: &HashMap<String, String>,
) {
    let remap = |key: &mut String| {
        if let Some(&id) = panels.get(key) {
            *key = session_panel_key(id);
        }
    };
    remap(&mut window.active_panel);
    for panel in &mut window.panels {
        remap(&mut panel.id);
    }
    for tab in &mut window.tabs {
        remap(&mut tab.panel);
    }
    remap_tab_containers(&mut window.tabs, containers);
}

fn remap_tab_containers(tabs: &mut [TabSession], containers: &HashMap<String, String>) {
    for tab in tabs {
        tab.container = tab
            .container
            .as_ref()
            .and_then(|id| containers.get(id))
            .cloned();
    }
}

fn plan_containers<'a>(
    snapshot: &Snapshot,
    tabs: impl IntoIterator<Item = &'a TabSession>,
    private: bool,
    cx: &App,
) -> Result<(Containers, HashMap<String, String>)> {
    let current = &cx.global::<BrowserApp>().profile.containers;
    if private {
        return Ok(((**current).clone(), HashMap::new()));
    }
    map_snapshot_containers(
        &snapshot.containers,
        tabs,
        snapshot.is_local_capture(),
        current,
        container_storage_exists,
    )
}

/// Maps saved container IDs to local ones. Only a capture from this profile
/// reuses an existing container; any other snapshot gets fresh identities
/// whose storage does not exist yet.
fn map_snapshot_containers<'a>(
    identities: &[Identity],
    tabs: impl IntoIterator<Item = &'a TabSession>,
    local: bool,
    current: &Containers,
    storage_exists: impl Fn(&str) -> Result<bool>,
) -> Result<(Containers, HashMap<String, String>)> {
    let known: HashSet<_> = identities.iter().map(|entry| entry.id.as_str()).collect();
    for tab in tabs {
        validate_tab_identity(tab, current, &known, local)?;
    }
    let mut draft = current.clone();
    let mut ids = HashMap::new();
    for identity in identities {
        let id = if local && current.find(&identity.id).is_some() {
            identity.id.clone()
        } else {
            allocate_fresh_identity(&mut draft, identity, &storage_exists)?
        };
        ids.insert(identity.id.clone(), id);
    }
    if &draft != current {
        toml::to_string_pretty(&draft).context("Encode restored containers")?;
    }
    Ok((draft, ids))
}

fn validate_tab_identity(
    tab: &TabSession,
    current: &Containers,
    known: &HashSet<&str>,
    local: bool,
) -> Result<()> {
    let saved = tab.container.as_deref();
    ensure!(
        saved.is_none_or(|id| known.contains(id)),
        "Snapshot tab has no saved container definition"
    );
    if let Some(required) = current.assigned(&tab.url) {
        ensure!(
            local && saved == Some(required.as_str()),
            "Snapshot restore conflicts with a container site rule; change the rule or open in a private window"
        );
    }
    Ok(())
}

fn allocate_fresh_identity(
    draft: &mut Containers,
    identity: &Identity,
    storage_exists: &impl Fn(&str) -> Result<bool>,
) -> Result<String> {
    loop {
        let id = draft
            .edit(identity.draft())
            .map_err(|error| anyhow!(error))?;
        if !storage_exists(&id)? {
            return Ok(id);
        }
        draft.remove(&id);
    }
}

fn publish_containers(containers: Containers, cx: &mut App) -> Result<()> {
    let app = cx.global::<BrowserApp>();
    let path = app
        .profile
        .prefs
        .borrow()
        .local_path()
        .with_file_name("containers.toml");
    containers.save(&path).map_err(|error| anyhow!(error))?;
    let config = Arc::new(containers);
    if let Some(engine) = &app.engine {
        engine.send(Command::UpdateContainers(config.clone()));
    }
    cx.global_mut::<BrowserApp>().profile.containers = config.clone();
    for browser in windows(cx).iter().filter_map(BrowserWindow::entity) {
        browser.update(cx, |browser, cx| browser.set_containers(config.clone(), cx));
    }
    Ok(())
}

fn plan_panels(
    saved: &[crate::panel_layout::Panel],
    containers: &HashMap<String, String>,
    match_name: bool,
    cx: &App,
) -> Result<(PanelLayout, HashMap<String, PanelId>)> {
    let prefs = &cx.global::<BrowserApp>().profile.prefs;
    let mut layout = prefs.borrow().panel_layout().clone();
    let ids = add_missing_panels(saved, containers, match_name, &mut layout)?;
    layout.validate().map_err(|error| anyhow!(error))?;
    if &layout != prefs.borrow().panel_layout() {
        toml::Value::try_from(&layout).context("Encode restored panel layout")?;
    }
    Ok((layout, ids))
}

fn publish_restore_config(
    draft: Containers,
    layout: Option<PanelLayout>,
    cx: &mut App,
) -> Result<()> {
    let profile = &cx.global::<BrowserApp>().profile;
    let containers_changed = draft != *profile.containers;
    let prefs = profile.prefs.clone();
    if containers_changed {
        publish_containers(draft, cx)?;
    }
    if let Some(layout) = layout
        && &layout != prefs.borrow().panel_layout()
    {
        prefs
            .borrow_mut()
            .save_panel_layout(layout)
            .map_err(|error| anyhow!(error))?;
        cx.refresh_windows();
    }
    Ok(())
}

fn add_missing_panels(
    saved: &[crate::panel_layout::Panel],
    containers: &HashMap<String, String>,
    match_name: bool,
    layout: &mut PanelLayout,
) -> Result<HashMap<String, PanelId>> {
    let mut ids = HashMap::new();
    let mut used = HashSet::new();
    for panel in saved {
        ensure!(i64::try_from(panel.id).is_ok(), "Invalid saved panel ID");
        let key = session_panel_key(panel.id);
        let draft = adapt_panel(panel.clone(), containers);
        let id = if match_name {
            let matching = layout
                .panels()
                .iter()
                .find(|panel| panel.name == draft.name && !used.contains(&panel.id));
            match matching {
                Some(panel) => panel.id,
                None => layout.insert(draft),
            }
        } else {
            layout
                .restore_missing_panel(draft)
                .map_err(|error| anyhow!(error))?
        };
        used.insert(id);
        ids.insert(key, id);
    }
    Ok(ids)
}

fn adapt_panel(
    mut panel: crate::panel_layout::Panel,
    ids: &HashMap<String, String>,
) -> crate::panel_layout::Panel {
    panel.default_container = panel.default_container.and_then(|id| ids.get(&id).cloned());
    panel.drop_container = panel.drop_container.and_then(|id| {
        if id.is_empty() {
            Some(id)
        } else {
            ids.get(&id).cloned()
        }
    });
    panel
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::{HashMap, HashSet};

    use chrono::Utc;

    use super::{
        adapt_panel, add_missing_panels, map_snapshot_containers, remap_window,
        validate_tab_identity, window_destinations,
    };
    use crate::containers::Containers;
    use crate::panel_layout::{Panel, PanelLayout};
    use crate::session::{PanelSession, TabSession, WindowSession};
    use crate::snapshots::{Identity, Snapshot};

    const WORK: &str = r#"
[[container]]
id = "work"
name = "Work"
color = "blue"
icon = "briefcase"
sites = ["work.test"]
"#;

    fn tab(container: Option<&str>, url: &str) -> TabSession {
        TabSession {
            id: 1,
            panel: "panel-7".into(),
            container: container.map(String::from),
            url: url.into(),
            ..TabSession::default()
        }
    }

    fn window(tabs: Vec<TabSession>) -> WindowSession {
        WindowSession {
            active_panel: "panel-7".into(),
            active_tab: None,
            panels: vec![PanelSession {
                id: "panel-7".into(),
                active_tab: None,
                hidden: false,
            }],
            tabs,
        }
    }

    #[test]
    fn whole_snapshot_restores_keep_saved_private_windows_private() {
        let mut snapshot = Snapshot::new(
            Utc::now(),
            false,
            Vec::new(),
            Vec::new(),
            vec![window(Vec::new()), window(Vec::new())],
        );
        snapshot.private_windows.insert(1);
        let flags = |index, private| {
            window_destinations(&snapshot, index, private)
                .unwrap()
                .into_iter()
                .map(|(_, private)| private)
                .collect::<Vec<_>>()
        };
        assert_eq!(flags(None, false), [false, true]);
        assert_eq!(flags(None, true), [true, true]);
        // One chosen window opens where the user asked.
        assert_eq!(flags(Some(1), false), [false]);
        assert!(window_destinations(&snapshot, Some(2), false).is_err());
    }

    #[test]
    fn remapping_moves_known_panels_and_drops_unknown_containers() {
        let mut saved = window(vec![tab(Some("old"), "a"), tab(Some("gone"), "b")]);
        saved.tabs[1].panel = "tabs".into();
        let panels = HashMap::from([("panel-7".to_owned(), 4)]);
        let containers = HashMap::from([("old".to_owned(), "identity-3".to_owned())]);
        remap_window(&mut saved, &panels, &containers);
        assert_eq!(saved.active_panel, "panel-4");
        assert_eq!(saved.panels[0].id, "panel-4");
        assert_eq!(saved.tabs[0].panel, "panel-4");
        assert_eq!(saved.tabs[1].panel, "tabs");
        assert_eq!(saved.tabs[0].container.as_deref(), Some("identity-3"));
        assert_eq!(saved.tabs[1].container, None);
    }

    #[test]
    fn tab_identities_need_a_saved_definition_and_must_honor_site_rules() {
        let current = Containers::parse(WORK).unwrap();
        let known = HashSet::from(["work"]);
        let check = |tab: &TabSession, local| validate_tab_identity(tab, &current, &known, local);
        assert!(check(&tab(Some("other"), "https://a.test/"), true).is_err());
        assert!(check(&tab(Some("work"), "https://a.test/"), false).is_ok());
        // A site rule only accepts the same local container.
        let assigned = "https://mail.work.test/";
        assert!(check(&tab(Some("work"), assigned), true).is_ok());
        assert!(check(&tab(Some("work"), assigned), false).is_err());
        assert!(check(&tab(None, assigned), true).is_err());
    }

    #[test]
    fn only_local_captures_reuse_containers_and_fresh_ones_skip_existing_storage() {
        let current = Containers::parse(WORK).unwrap();
        let work = Identity::from(current.find("work").unwrap());
        let tabs = [tab(Some("work"), "https://a.test/")];
        let no_storage = |_: &str| Ok(false);

        let (draft, ids) = map_snapshot_containers(
            std::slice::from_ref(&work),
            &tabs,
            true,
            &current,
            no_storage,
        )
        .unwrap();
        assert_eq!(ids["work"], "work");
        assert_eq!(draft, current);

        // A foreign snapshot never joins a local container, and a fresh ID
        // whose storage already exists is discarded.
        let probed = RefCell::new(Vec::new());
        let first_taken = |id: &str| {
            probed.borrow_mut().push(id.to_owned());
            Ok(probed.borrow().len() == 1)
        };
        let (draft, ids) = map_snapshot_containers(
            std::slice::from_ref(&work),
            &tabs,
            false,
            &current,
            first_taken,
        )
        .unwrap();
        let probed = probed.into_inner();
        assert_eq!(probed.len(), 2);
        assert_eq!(ids["work"], probed[1]);
        assert!(draft.find(&probed[0]).is_none());
        assert_eq!(draft.find(&probed[1]).unwrap().name, "Work");
        assert!(draft.find("work").is_some());

        // Tabs are validated before any identity is allocated.
        let error = map_snapshot_containers(
            std::slice::from_ref(&work),
            &[tab(Some("missing"), "https://a.test/")],
            false,
            &current,
            no_storage,
        )
        .unwrap_err();
        assert_eq!(
            error.to_string(),
            "Snapshot tab has no saved container definition"
        );
    }

    #[test]
    fn sidebery_panels_match_by_name_once_and_native_panels_keep_their_ids() {
        let saved = |id, name: &str| Panel {
            id,
            name: name.into(),
            ..Panel::default()
        };
        let mut layout = PanelLayout::default();
        let ids = add_missing_panels(
            &[saved(20, "Reddit"), saved(21, "Reddit")],
            &HashMap::new(),
            true,
            &mut layout,
        )
        .unwrap();
        assert_eq!(ids["panel-20"], 1);
        assert_eq!(ids["panel-21"], 4);
        assert_eq!(layout.find(4).unwrap().name, "Reddit");

        let mut layout = PanelLayout::default();
        let ids = add_missing_panels(
            &[saved(9, "Saved"), saved(1, "Renamed")],
            &HashMap::new(),
            false,
            &mut layout,
        )
        .unwrap();
        assert_eq!((ids["panel-9"], ids["reddit"]), (9, 1));
        assert_eq!(layout.find(1).unwrap().name, "Reddit");
        // Sidebery imports would otherwise insert an unsaveable panel key.
        let error = add_missing_panels(
            &[saved(usize::MAX, "x")],
            &HashMap::new(),
            true,
            &mut layout,
        )
        .unwrap_err();
        assert_eq!(error.to_string(), "Invalid saved panel ID");
    }

    #[test]
    fn adapted_panels_keep_the_temporary_drop_container_and_drop_unknown_ones() {
        let ids = HashMap::from([("old".to_owned(), "identity-3".to_owned())]);
        let panel = |default: &str, drop: &str| Panel {
            default_container: Some(default.into()),
            drop_container: Some(drop.into()),
            ..Panel::default()
        };
        let adapted = adapt_panel(panel("old", ""), &ids);
        assert_eq!(adapted.default_container.as_deref(), Some("identity-3"));
        assert_eq!(adapted.drop_container.as_deref(), Some(""));
        let adapted = adapt_panel(panel("gone", "gone"), &ids);
        assert_eq!(
            (adapted.default_container, adapted.drop_container),
            (None, None)
        );
    }
}
