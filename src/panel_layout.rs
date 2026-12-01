//! Stable tab-panel identities and the order saved in browser preferences.

use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::bookmarks::BookmarkId;
use crate::containers::ContainerColor;
use crate::tabs::PanelId;

macro_rules! panel_icons {
    ($first:ident => $first_asset:literal, $($variant:ident => $asset:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
        #[serde(rename_all = "snake_case")]
        pub enum PanelIcon { #[default] $first, $($variant),+ }

        impl PanelIcon {
            pub const ALL: &[Self] = &[Self::$first, $(Self::$variant),+];

            pub fn asset(self) -> &'static [u8] {
                match self {
                    Self::$first => include_bytes!(concat!("../assets/icons/", $first_asset, ".svg")),
                    $(Self::$variant => include_bytes!(concat!("../assets/icons/", $asset, ".svg"))),+
                }
            }

            pub fn label(self) -> &'static str {
                match self { Self::$first => stringify!($first), $(Self::$variant => stringify!($variant)),+ }
            }
        }
    };
}

panel_icons! {
    Tabs => "tabs",
    Books => "books",
    Code => "code",
    CircleOutline => "circle-o",
    Play => "play",
    Mail => "mail",
    Person => "man",
    Archive => "archive",
    Clipboard => "clipboard",
    Book => "book",
    Coffee => "coffee",
    Search => "search",
    Lock => "lock",
    Education => "edu",
    Flask => "flask",
    Gamepad => "gamepad",
    Fingerprint => "fingerprint",
    Briefcase => "briefcase",
    Dollar => "dollar",
    Cart => "cart",
    Circle => "circle",
    Gift => "gift",
    Vacation => "vacation",
    Food => "food",
    Fruit => "fruit",
    Pet => "pet",
    Tree => "tree",
    Chill => "chill",
    Fence => "fence",
    Robot => "robot",
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavControl {
    AddPanel,
    Settings,
    Search,
    Remute,
    Collapse,
    Expand,
    Bookmarks,
    History,
    RecentlyClosed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NavItem {
    Panels,
    Spacer,
    Delimiter,
    Control(NavControl),
}

pub const DEFAULT_NAV_LAYOUT: &str = "panels add_tp sp-0 settings";

pub fn nav_items(text: &str) -> Result<Vec<NavItem>, String> {
    let mut seen = HashSet::new();
    let items = text
        .split_whitespace()
        .map(|token| {
            if !seen.insert(token) {
                return Err(format!("Duplicate navigation item {token:?}"));
            }
            nav_item(token)
        })
        .collect::<Result<Vec<_>, _>>()?;
    if !items.contains(&NavItem::Panels) {
        return Err("Navigation layout needs a 'panels' item".into());
    }
    Ok(items)
}

fn nav_item(token: &str) -> Result<NavItem, String> {
    let control = match token {
        "panels" => return Ok(NavItem::Panels),
        "add_tp" => NavControl::AddPanel,
        "settings" => NavControl::Settings,
        "search" => NavControl::Search,
        "remute_audio_tabs" => NavControl::Remute,
        "collapse" => NavControl::Collapse,
        "expand" => NavControl::Expand,
        "bookmarks" => NavControl::Bookmarks,
        "history" => NavControl::History,
        "recently_closed" => NavControl::RecentlyClosed,
        token if token.starts_with("sp-") => return Ok(NavItem::Spacer),
        token if token.starts_with("sd-") => return Ok(NavItem::Delimiter),
        _ => return Err(format!("Unknown navigation item {token:?}")),
    };
    Ok(NavItem::Control(control))
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct NewTabButton {
    pub url: Option<String>,
    pub container: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Panel {
    pub id: PanelId,
    pub name: String,
    pub icon: PanelIcon,
    pub color: ContainerColor,
    // The four original panels store their container in the scalar preferences.
    pub default_container: Option<String>,
    /// Empty means no override; an empty ID explicitly selects the temporary session.
    pub drop_container: Option<String>,
    pub move_rules: Vec<MoveRule>,
    pub move_excluded_to: Option<PanelId>,
    pub locked_panel: bool,
    pub skip_on_switching: bool,
    pub no_empty: bool,
    pub new_tab_buttons: Vec<NewTabButton>,
    pub linked_bookmark_folder: Option<BookmarkId>,
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            id: 0,
            name: "Tabs".into(),
            icon: PanelIcon::Tabs,
            color: ContainerColor::Toolbar,
            default_container: None,
            drop_container: None,
            move_rules: Vec::new(),
            move_excluded_to: None,
            locked_panel: false,
            skip_on_switching: false,
            no_empty: false,
            new_tab_buttons: Vec::new(),
            linked_bookmark_folder: None,
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct MoveRule {
    pub url: String,
    pub container: Option<String>,
    pub top_level_only: bool,
}

impl MoveRule {
    pub fn matches(&self, url: &str, container: Option<&str>, top_level: bool) -> bool {
        if self.top_level_only && !top_level {
            return false;
        }
        if let Some(assigned) = self.container.as_deref() {
            if assigned != container.unwrap_or("") {
                return false;
            }
        }
        if self.url.is_empty() {
            return self.container.is_some();
        }
        match rule_regex(&self.url) {
            Some(Ok(pattern)) => pattern.is_match(url),
            Some(Err(_)) => false,
            None => url.contains(&self.url),
        }
    }
}

fn rule_regex(pattern: &str) -> Option<Result<regex::Regex, regex::Error>> {
    let pattern = pattern.strip_prefix('/')?.strip_suffix('/')?;
    Some(regex::Regex::new(pattern))
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AuxiliaryPanelKind {
    Bookmarks,
    History,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct AuxiliaryPanel {
    pub id: PanelId,
    pub kind: AuxiliaryPanelKind,
    pub name: String,
    pub icon: PanelIcon,
    pub color: ContainerColor,
    #[serde(default)]
    pub root: Option<BookmarkId>,
    #[serde(default)]
    pub recent: bool,
    #[serde(default)]
    pub auto_convert: bool,
    #[serde(default)]
    pub hidden: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PanelLayout {
    next_id: PanelId,
    panels: Vec<Panel>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    auxiliary: Vec<AuxiliaryPanel>,
}

impl Default for PanelLayout {
    fn default() -> Self {
        let presets = [
            ("Tabs", PanelIcon::Search, ContainerColor::Blue, None),
            (
                "Reddit",
                PanelIcon::Tabs,
                ContainerColor::Purple,
                Some("https://reddit.com"),
            ),
            (
                "Youtube",
                PanelIcon::Play,
                ContainerColor::Red,
                Some("https://youtube.com"),
            ),
            ("Globalcomix", PanelIcon::Code, ContainerColor::Blue, None),
        ];
        let panels = presets.into_iter().enumerate().map(legacy_panel).collect();
        Self {
            next_id: presets.len(),
            panels,
            auxiliary: Vec::new(),
        }
    }
}

fn legacy_panel(
    (id, (name, icon, color, url)): (PanelId, (&str, PanelIcon, ContainerColor, Option<&str>)),
) -> Panel {
    let new_tab_buttons = url
        .into_iter()
        .map(|url| NewTabButton {
            url: Some(url.into()),
            container: None,
        })
        .collect();
    Panel {
        id,
        name: name.into(),
        icon,
        color,
        new_tab_buttons,
        ..Panel::default()
    }
}

impl PanelLayout {
    pub fn panels(&self) -> &[Panel] {
        &self.panels
    }

    pub fn find(&self, id: PanelId) -> Option<&Panel> {
        self.panels.iter().find(|panel| panel.id == id)
    }

    pub fn auxiliary_panels(&self) -> &[AuxiliaryPanel] {
        &self.auxiliary
    }

    pub fn find_auxiliary(&self, id: PanelId) -> Option<&AuxiliaryPanel> {
        self.auxiliary.iter().find(|panel| panel.id == id)
    }

    pub fn save_auxiliary(&mut self, mut panel: AuxiliaryPanel) -> PanelId {
        if let Some(existing) = self.auxiliary.iter_mut().find(|item| item.id == panel.id) {
            *existing = panel;
            return existing.id;
        }
        panel.id = self.next_id;
        self.next_id += 1;
        let id = panel.id;
        self.auxiliary.push(panel);
        id
    }

    pub fn remove_auxiliary(&mut self, id: PanelId) {
        self.auxiliary.retain(|panel| panel.id != id);
    }

    pub fn update(&mut self, panel: Panel) {
        let destination = self.panels.iter_mut().find(|entry| entry.id == panel.id);
        if let Some(destination) = destination {
            *destination = panel;
        }
    }

    pub fn insert(&mut self, mut panel: Panel) -> PanelId {
        let id = self.next_id;
        self.next_id += 1;
        panel.id = id;
        self.panels.push(panel);
        id
    }

    pub fn remove(&mut self, id: PanelId) {
        if self.panels.len() <= 1 {
            return;
        }
        self.panels.retain(|panel| panel.id != id);
        for panel in &mut self.panels {
            if panel.move_excluded_to == Some(id) {
                panel.move_excluded_to = None;
            }
        }
    }

    pub fn reorder(&mut self, source: PanelId, target: PanelId) {
        let Some(from) = self.index(source) else {
            return;
        };
        let Some(to) = self.index(target) else { return };
        let panel = self.panels.remove(from);
        self.panels.insert(to, panel);
    }

    fn index(&self, id: PanelId) -> Option<usize> {
        self.panels.iter().position(|panel| panel.id == id)
    }

    pub fn route_tab(
        &self,
        current: PanelId,
        url: &str,
        container: Option<&str>,
        top_level: bool,
    ) -> Option<PanelId> {
        let route = self.panels.iter().find(|panel| {
            panel
                .move_rules
                .iter()
                .any(|rule| rule.matches(url, container, top_level))
        });
        if let Some(panel) = route {
            return (panel.id != current).then_some(panel.id);
        }
        let panel = self.find(current)?;
        if panel.move_rules.is_empty()
            || !(url.starts_with("https://") || url.starts_with("http://"))
        {
            return None;
        }
        panel.move_excluded_to.filter(|&id| id != current)
    }

    pub fn validate(&self) -> Result<(), String> {
        let mut ids = HashSet::new();
        for panel in &self.panels {
            if panel.id >= self.next_id || !ids.insert(panel.id) || panel.name.trim().is_empty() {
                return Err(format!(
                    "invalid tab panel {:?} (ID {})",
                    panel.name, panel.id
                ));
            }
        }
        for panel in &self.panels {
            for rule in &panel.move_rules {
                if let Some(Err(error)) = rule_regex(&rule.url) {
                    return Err(format!("Invalid URL rule for {}: {error}", panel.name));
                }
            }
        }
        for panel in &self.auxiliary {
            if panel.id >= self.next_id || !ids.insert(panel.id) || panel.name.trim().is_empty() {
                return Err(format!(
                    "invalid auxiliary panel {:?} (ID {})",
                    panel.name, panel.id
                ));
            }
        }
        if self.panels.is_empty() || self.next_id == usize::MAX {
            return Err("expected at least one tab panel and a valid next ID".into());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn move_rules_prefer_matches_and_exclude_nonmatching_web_pages() {
        let mut layout = PanelLayout::default();
        let notes = layout.insert(Panel {
            name: "Notes".into(),
            move_rules: vec![MoveRule {
                url: r"/^https:\/\/notes\.example\//".into(),
                container: Some("work".into()),
                top_level_only: true,
            }],
            move_excluded_to: Some(0),
            ..Panel::default()
        });
        let url = "https://notes.example/work";
        assert_eq!(layout.route_tab(0, url, Some("work"), true), Some(notes));
        assert_eq!(layout.route_tab(0, url, Some("work"), false), None);
        assert_eq!(layout.route_tab(0, url, None, true), None);
        assert_eq!(
            layout.route_tab(notes, "https://elsewhere.example/", Some("work"), true),
            Some(0)
        );
        assert_eq!(
            layout.route_tab(notes, "about:blank", Some("work"), true),
            None
        );
    }

    #[test]
    fn panel_layout_orders_stable_ids_and_never_reuses_a_removed_id() {
        let mut layout = PanelLayout::default();
        let id = layout.insert(Panel {
            name: "Research".into(),
            ..Panel::default()
        });
        layout.reorder(id, 1);
        assert_eq!(
            layout
                .panels()
                .iter()
                .map(|panel| panel.id)
                .collect::<Vec<_>>(),
            [0, id, 1, 2, 3]
        );
        assert_eq!(layout.find(id).unwrap().name, "Research");
        layout.remove(id);
        assert!(layout.find(id).is_none());
        assert_ne!(layout.insert(Panel::default()), id);
        layout.validate().unwrap();
    }
}
