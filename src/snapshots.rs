//! Native saved snapshots, separate from the startup session.

mod export;
#[cfg(test)]
mod invariant_fuzz;
mod selection;
mod sidebery;
mod store;
#[cfg(test)]
mod tests;

use std::collections::{BTreeSet, HashSet};
use std::time::Duration;

use anyhow::{Result, ensure};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use crate::containers::{Container, ContainerColor};
use crate::panel_layout::Panel;
use crate::prefs::Prefs;
use crate::session::WindowSession;

pub(crate) use export::{Format, export_auto};
pub(crate) use selection::{TabKey, select_tabs, tab_depths};
pub(crate) use store::{Entry, Store};

const VERSION: u32 = 1;
const DAY_SECONDS: u64 = 86_400;

#[derive(Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Snapshot {
    version: u32,
    #[serde(default, skip_serializing)]
    capture_profile: Option<String>,
    pub(crate) created: DateTime<Utc>,
    pub(crate) automatic: bool,
    pub(crate) panels: Vec<Panel>,
    pub(crate) containers: Vec<Identity>,
    pub(crate) windows: Vec<WindowSession>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub(crate) global_pins: BTreeSet<TabKey>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub(crate) private_windows: BTreeSet<usize>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) sidebery_import: bool,
}

#[derive(Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Identity {
    pub(crate) id: String,
    name: String,
    color: ContainerColor,
    icon: String,
}

impl From<&Container> for Identity {
    fn from(container: &Container) -> Self {
        Self {
            id: container.id.clone(),
            name: container.name.clone(),
            color: container.color,
            icon: container.icon.clone(),
        }
    }
}

impl Identity {
    pub(crate) fn draft(&self) -> Container {
        Container {
            name: self.name.clone(),
            color: self.color,
            icon: self.icon.clone(),
            ..Container::draft()
        }
    }
}

impl Snapshot {
    pub(crate) fn new(
        created: DateTime<Utc>,
        automatic: bool,
        panels: Vec<Panel>,
        containers: Vec<Identity>,
        windows: Vec<WindowSession>,
    ) -> Self {
        let mut snapshot = Self {
            version: VERSION,
            capture_profile: None,
            created,
            automatic,
            panels,
            containers,
            windows,
            global_pins: BTreeSet::new(),
            private_windows: BTreeSet::new(),
            sidebery_import: false,
        };
        snapshot.discard_profile_data();
        snapshot
    }

    pub(crate) fn is_local_capture(&self) -> bool {
        self.capture_profile.is_some()
    }

    fn discard_profile_data(&mut self) {
        for tab in self.windows.iter_mut().flat_map(|window| &mut window.tabs) {
            tab.history = None;
            tab.favicon_key = None;
        }
    }

    fn validate(&self) -> Result<()> {
        ensure!(
            self.version == VERSION,
            "Unsupported snapshot version {}",
            self.version
        );
        ensure!(!self.windows.is_empty(), "Snapshot has no windows");
        for window in &self.windows {
            validate_window(window)?;
        }
        let panel_ids: HashSet<_> = self.panels.iter().map(|panel| panel.id).collect();
        ensure!(
            panel_ids.len() == self.panels.len(),
            "Duplicate panel IDs in snapshot"
        );
        let container_ids: HashSet<_> = self.containers.iter().map(|entry| &entry.id).collect();
        ensure!(
            container_ids.len() == self.containers.len(),
            "Duplicate container IDs in snapshot"
        );
        Ok(())
    }

    pub(crate) fn same_content(&self, previous: &Self) -> bool {
        self.windows == previous.windows
            && self.panels == previous.panels
            && self.containers == previous.containers
            && self.global_pins == previous.global_pins
            && self.private_windows == previous.private_windows
    }
}

fn validate_window(window: &WindowSession) -> Result<()> {
    ensure!(!window.tabs.is_empty(), "Snapshot has an empty window");
    let panels: HashSet<_> = window
        .panels
        .iter()
        .map(|panel| panel.id.as_str())
        .collect();
    ensure!(
        panels.len() == window.panels.len(),
        "Duplicate panel in saved window"
    );
    let mut ids = HashSet::new();
    for tab in &window.tabs {
        ensure!(
            panels.contains(tab.panel.as_str()),
            "Snapshot tab has no saved panel"
        );
        ensure!(
            tab.parent.is_none_or(|parent| ids.contains(&parent)),
            "Snapshot parent must precede its child"
        );
        ensure!(ids.insert(tab.id), "Duplicate tab IDs in a snapshot window");
    }
    Ok(())
}

pub(crate) fn interval(prefs: &Prefs) -> Option<Duration> {
    let value = prefs.int("snapshots.interval") as u64;
    let unit = match prefs.str("snapshots.interval_unit") {
        "hr" => 3_600,
        "day" => DAY_SECONDS,
        _ => 60,
    };
    (value > 0).then(|| Duration::from_secs(value * unit))
}

#[derive(Clone, Copy)]
pub(crate) enum Limit {
    Unlimited,
    Count(u64),
    Bytes(u64),
    Age(Duration),
}

impl Limit {
    pub(crate) fn read(prefs: &Prefs) -> Self {
        let value = prefs.int("snapshots.limit") as u64;
        match (value, prefs.str("snapshots.limit_unit")) {
            (0, _) => Self::Unlimited,
            (_, "kb") => Self::Bytes(value * 1024),
            (_, "day") => Self::Age(Duration::from_secs(value * DAY_SECONDS)),
            _ => Self::Count(value),
        }
    }
}
