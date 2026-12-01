//! On-disk browser session. Tab identifiers are local to each window.

use serde::{Deserialize, Serialize};

pub type TabId = u64;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionFile {
    pub windows: Vec<WindowSession>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowSession {
    pub active_panel: String,
    pub panels: Vec<PanelSession>,
    /// Pinned tabs first, followed by the panel trees in display order (preorder).
    pub tabs: Vec<TabSession>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelSession {
    pub id: String,
    pub active_tab: Option<TabId>,
    #[serde(default)]
    pub hidden: bool,
}

#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabSession {
    pub id: TabId,
    pub panel: String,
    pub parent: Option<TabId>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub folded: bool,
    pub container: Option<String>,
    pub custom_title: Option<String>,
    pub color: Option<u32>,
    pub url: String,
    pub title: String,
    pub favicon_key: Option<String>,
    /// Standard base64 of the serialized WebKit back/forward session state.
    pub history: Option<String>,
}
