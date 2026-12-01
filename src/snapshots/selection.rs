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
