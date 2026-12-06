use std::collections::{HashMap, HashSet};

use crate::session::{TabId, TabSession, WindowSession};

#[derive(
    Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd, serde::Deserialize, serde::Serialize,
)]
pub(crate) struct TabKey(pub(crate) usize, pub(crate) TabId);

pub(crate) fn tab_depths(window: &WindowSession) -> HashMap<TabId, usize> {
    let mut depths = HashMap::new();
    for tab in &window.tabs {
        let level = tab
            .parent
            .and_then(|parent| depths.get(&parent))
            .map_or(0, |depth| depth + 1);
        depths.insert(tab.id, level);
    }
    depths
}

pub(crate) fn select_tabs(
    windows: &[WindowSession],
    selected: &HashSet<TabKey>,
) -> Vec<TabSession> {
    let mut tabs = Vec::with_capacity(selected.len());
    for (index, window) in windows.iter().enumerate() {
        append_selected(&mut tabs, index, window, selected);
    }
    tabs
}

fn append_selected(
    tabs: &mut Vec<TabSession>,
    index: usize,
    window: &WindowSession,
    selected: &HashSet<TabKey>,
) {
    let mut ancestors = HashMap::new();
    let mut pins = HashMap::new();
    for tab in &window.tabs {
        let parent = tab.parent.and_then(|parent| ancestors[&parent]);
        if !selected.contains(&TabKey(index, tab.id)) {
            ancestors.insert(tab.id, parent);
            continue;
        }
        let id = tabs.len() as TabId + 1;
        let linked_pin = tab.linked_pin.and_then(|pin| pins.get(&pin).copied());
        tabs.push(TabSession {
            id,
            parent,
            linked_pin,
            ..tab.clone()
        });
        ancestors.insert(tab.id, Some(id));
        if tab.pinned {
            pins.insert(tab.id, id);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::{TabKey, select_tabs};
    use crate::session::{PanelSession, TabSession, WindowSession};

    #[test]
    fn selected_branch_preserves_saved_metadata_when_ancestor_is_omitted() {
        let ancestor = TabSession {
            id: 10,
            panel: "research".into(),
            url: "https://example.net".into(),
            ..TabSession::default()
        };
        let branch = TabSession {
            id: 20,
            parent: Some(10),
            panel: "research".into(),
            url: "https://example.net/articles".into(),
            title: "Articles".into(),
            custom_title: Some("Read later".into()),
            color: Some(0x123456),
            container: Some("work".into()),
            folded: true,
            keep_loaded: true,
            ..TabSession::default()
        };
        let child = TabSession {
            id: 30,
            parent: Some(20),
            panel: "research".into(),
            url: "https://example.net/articles/first".into(),
            title: "First article".into(),
            container: Some("work".into()),
            ..TabSession::default()
        };
        let window = WindowSession {
            active_panel: "research".into(),
            active_tab: Some(10),
            panels: vec![PanelSession {
                id: "research".into(),
                active_tab: Some(10),
                hidden: false,
            }],
            tabs: vec![ancestor, branch.clone(), child.clone()],
        };
        let selected = HashSet::from([TabKey(0, 30), TabKey(0, 20)]);

        assert_eq!(
            select_tabs(&[window], &selected),
            [
                TabSession {
                    id: 1,
                    parent: None,
                    ..branch
                },
                TabSession {
                    id: 2,
                    parent: Some(1),
                    ..child
                },
            ]
        );
    }

    #[test]
    fn selection_bridges_omitted_tabs_and_keeps_only_pinned_links() {
        let tab = |id, parent, pinned, linked_pin| TabSession {
            id,
            parent,
            pinned,
            linked_pin,
            ..TabSession::default()
        };
        let window = WindowSession {
            active_panel: "tabs".into(),
            active_tab: None,
            panels: Vec::new(),
            tabs: vec![
                tab(1, None, true, None),
                // An unpinned opener keeps its group link in the live window.
                tab(2, None, false, None),
                tab(3, None, false, Some(1)),
                tab(4, Some(3), false, None),
                tab(5, Some(4), false, Some(2)),
            ],
        };
        let selected = [1, 2, 3, 5].map(|id| TabKey(0, id));
        let tabs = select_tabs(&[window], &HashSet::from(selected));
        let links: Vec<_> = tabs
            .iter()
            .map(|tab| (tab.id, tab.parent, tab.linked_pin))
            .collect();
        assert_eq!(
            links,
            [
                (1, None, None),
                (2, None, None),
                (3, None, Some(1)),
                (4, Some(3), None)
            ]
        );
    }
}
