//! Stable tab-panel identities and the order saved in browser preferences.

#[cfg(feature = "panels")]
use std::collections::HashSet;

use serde::{Deserialize, Serialize};

use crate::bookmarks::BookmarkId;
use crate::colors::ContainerColor;
#[cfg(feature = "panels")]
use crate::containers::AGENT_CONTAINER;
use crate::tabs::PanelId;

macro_rules! panel_icons {
    ($first:ident => $first_asset:literal, $($variant:ident => $asset:literal),+ $(,)?) => {
        #[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
        #[serde(rename_all = "snake_case")]
        pub enum PanelIcon { #[default] $first, $($variant),+ }

        impl PanelIcon {
#[cfg(feature = "panels")]
            pub const ALL: &[Self] = &[Self::$first, $(Self::$variant),+];

            pub fn asset(self) -> &'static [u8] {
                match self {
                    Self::$first => include_bytes!(concat!("../assets/icons/", $first_asset, ".svg")),
                    $(Self::$variant => include_bytes!(concat!("../assets/icons/", $asset, ".svg"))),+
                }
            }

#[cfg(feature = "panels")]
            pub fn label(self) -> &'static str {
                match self { Self::$first => stringify!($first), $(Self::$variant => stringify!($variant)),+ }
            }

#[cfg(feature = "panels")]
            pub fn asset_name(self) -> &'static str {
                match self { Self::$first => $first_asset, $(Self::$variant => $asset),+ }
            }

#[cfg(feature = "panels")]
            pub fn container_icon(name: &str) -> Self {
                Self::ALL.iter().copied().find(|icon| icon.asset_name() == name).unwrap_or(Self::Fingerprint)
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
    Clock => "clock",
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
    Bookmarks => "bookmarks",
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg(feature = "panels")]
pub enum NavControl {
    AddPanel,
    Settings,
    Search,
    Remute,
    Collapse,
    Expand,
    #[cfg(feature = "panels")]
    Bookmarks,
    History,
    RecentlyClosed,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg(feature = "panels")]
pub enum NavItem {
    Panels,
    Panel(PanelId),
    Spacer(usize),
    Delimiter(usize),
    Picker,
    Control(NavControl),
}

#[cfg(feature = "panels")]
pub const DEFAULT_NAV_LAYOUT: &str = "panels add_tp sp-0 settings";

#[cfg(feature = "panels")]
pub fn nav_items(text: &str) -> Result<Vec<NavItem>, String> {
    let mut seen = HashSet::new();
    let items = text
        .split_whitespace()
        .enumerate()
        .map(|(index, token)| {
            if !seen.insert(token) {
                return Err(format!("Duplicate navigation item {token:?}"));
            }
            nav_item(index, token)
        })
        .collect::<Result<Vec<_>, _>>()?;
    if !items.contains(&NavItem::Panels) {
        return Err("Navigation layout needs a 'panels' item".into());
    }
    Ok(items)
}

#[cfg(feature = "panels")]
fn nav_item(index: usize, token: &str) -> Result<NavItem, String> {
    let control = match token {
        "panels" => return Ok(NavItem::Panels),
        "hdn" => return Ok(NavItem::Picker),
        "add_tp" => NavControl::AddPanel,
        "settings" => NavControl::Settings,
        "search" => NavControl::Search,
        "remute_audio_tabs" => NavControl::Remute,
        "collapse" => NavControl::Collapse,
        "expand" => NavControl::Expand,
        #[cfg(all(feature = "panels", feature = "bookmarks"))]
        "bookmarks" => NavControl::Bookmarks,
        "history" => NavControl::History,
        "recently_closed" => NavControl::RecentlyClosed,
        token if token.starts_with("sp-") => return Ok(NavItem::Spacer(index)),
        token if token.starts_with("sd-") => return Ok(NavItem::Delimiter(index)),
        _ => {
            return nav_panel_id(token)
                .map(NavItem::Panel)
                .ok_or_else(|| format!("Unknown navigation item {token:?}"));
        }
    };
    Ok(NavItem::Control(control))
}

#[cfg(feature = "panels")]
pub(crate) fn nav_panel_id(token: &str) -> Option<PanelId> {
    let suffix = token.strip_prefix("panel-")?;
    let id: PanelId = suffix.parse().ok()?;
    (id.to_string() == suffix).then_some(id)
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct NewTabButton {
    pub url: Option<String>,
    pub container: Option<String>,
}

#[cfg(feature = "panels")]
impl NewTabButton {
    pub(crate) fn is_separator(&self) -> bool {
        self.url.is_none() && self.container.is_none()
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct BookmarkViewSettings {
    pub recent: bool,
    pub auto_convert: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct Panel {
    pub id: PanelId,
    pub name: String,
    pub icon: PanelIcon,
    pub color: ContainerColor,
    pub custom_icon: Option<CustomPanelIcon>,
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bookmark_view: Option<BookmarkViewSettings>,
    /// The one panel whose tabs the shared browser-cli socket may list and control.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub agent: bool,
}

impl Panel {
    #[cfg(feature = "containers")]
    fn clear_container(&mut self, id: &str) {
        clear_container_slot(&mut self.default_container, id);
        clear_container_slot(&mut self.drop_container, id);
        self.move_rules.retain_mut(|rule| {
            if !clear_container_slot(&mut rule.container, id) {
                return true;
            }
            rule.disabled = true;
            !rule.url.is_empty()
        });
        self.new_tab_buttons.retain_mut(|shortcut| {
            let removed = clear_container_slot(&mut shortcut.container, id);
            !removed || shortcut.url.is_some()
        });
    }
}

#[cfg(feature = "containers")]
fn clear_container_slot(slot: &mut Option<String>, id: &str) -> bool {
    if slot.as_deref() != Some(id) {
        return false;
    }
    *slot = None;
    true
}

impl Default for Panel {
    fn default() -> Self {
        Self {
            id: 0,
            name: "Tabs".into(),
            icon: PanelIcon::Tabs,
            color: ContainerColor::Toolbar,
            custom_icon: None,
            default_container: None,
            drop_container: None,
            move_rules: Vec::new(),
            move_excluded_to: None,
            locked_panel: false,
            skip_on_switching: false,
            no_empty: false,
            new_tab_buttons: Vec::new(),
            linked_bookmark_folder: None,
            bookmark_view: None,
            agent: false,
        }
    }
}

/// The fixed panel for agent-controlled tabs, in the Agent container.
#[cfg(feature = "panels")]
fn agent_panel(id: PanelId) -> Panel {
    #[cfg(feature = "containers")]
    let default_container = Some(AGENT_CONTAINER.into());
    #[cfg(not(feature = "containers"))]
    let default_container = None;
    Panel {
        id,
        name: "Agent".into(),
        icon: PanelIcon::Robot,
        color: ContainerColor::Orange,
        default_container,
        agent: true,
        ..Panel::default()
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind", content = "value")]
pub enum CustomPanelIcon {
    Text(String),
    File(std::path::PathBuf),
}

#[cfg(feature = "panels")]
impl CustomPanelIcon {
    pub fn parse(text: &str) -> Result<Option<Self>, String> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(None);
        }
        if let Some(path) = text.strip_prefix("file:") {
            let path = std::path::PathBuf::from(path);
            if !path.is_absolute() || path.extension().is_none() {
                return Err("Use an absolute path to a local icon file.".into());
            }
            return Ok(Some(Self::File(path)));
        }
        let glyph = text.strip_prefix("text:").unwrap_or(text);
        if glyph.is_empty() || glyph.chars().count() > 3 {
            return Err("Enter up to three characters, or file:/path/to/icon.".into());
        }
        Ok(Some(Self::Text(glyph.into())))
    }

    pub fn editor_value(&self) -> String {
        match self {
            Self::Text(text) => format!("text:{text}"),
            Self::File(path) => format!("file:{}", path.display()),
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default)]
pub struct MoveRule {
    pub url: String,
    pub container: Option<String>,
    pub top_level_only: bool,
    pub disabled: bool,
}

#[cfg(feature = "panels")]
impl MoveRule {
    fn specificity(&self) -> usize {
        usize::from(self.container.is_some()) + usize::from(!self.url.is_empty())
    }

    pub fn matches(&self, url: &str, container: Option<&str>, top_level: bool) -> bool {
        if self.top_level_only && !top_level {
            return false;
        }
        if let Some(assigned) = self.container.as_deref()
            && assigned != container.unwrap_or("")
        {
            return false;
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

#[cfg(feature = "panels")]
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_tabs: Option<Panel>,
    #[serde(default)]
    pub locked_panel: bool,
    #[serde(default)]
    pub temporary: bool,
    #[serde(default)]
    pub skip_on_switching: bool,
    #[serde(default)]
    pub custom_icon: Option<CustomPanelIcon>,
}

#[cfg(feature = "panels")]
impl AuxiliaryPanel {
    pub(crate) fn new(kind: AuxiliaryPanelKind) -> Self {
        let (name, icon) = match kind {
            AuxiliaryPanelKind::Bookmarks => ("Bookmarks", PanelIcon::Bookmarks),
            AuxiliaryPanelKind::History => ("History", PanelIcon::Clock),
        };
        Self {
            id: PanelId::MAX,
            kind,
            name: name.into(),
            icon,
            color: ContainerColor::Toolbar,
            root: None,
            recent: false,
            auto_convert: false,
            hidden: false,
            locked_panel: false,
            temporary: false,
            skip_on_switching: false,
            custom_icon: None,
            source_tabs: None,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub struct PanelLayout {
    next_id: PanelId,
    panels: Vec<Panel>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    auxiliary: Vec<AuxiliaryPanel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    nav_order: Option<Vec<PanelId>>,
}

#[cfg(not(feature = "panels"))]
impl Default for PanelLayout {
    fn default() -> Self {
        Self {
            next_id: 1,
            panels: vec![Panel::default()],
            auxiliary: Vec::new(),
            nav_order: None,
        }
    }
}

#[cfg(feature = "panels")]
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
        let mut panels: Vec<_> = presets.into_iter().enumerate().map(legacy_panel).collect();
        panels.push(agent_panel(presets.len()));
        Self {
            next_id: presets.len() + 1,
            panels,
            auxiliary: Vec::new(),
            nav_order: None,
        }
    }
}

#[cfg(feature = "panels")]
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

#[cfg(feature = "panels")]
impl PanelLayout {
    pub fn agent_panel(&self) -> Option<PanelId> {
        self.panels
            .iter()
            .find(|panel| panel.agent)
            .map(|panel| panel.id)
    }

    /// Adds the Agent panel to layouts saved before it existed, and restores its container.
    pub(crate) fn ensure_agent_panel(&mut self) {
        let Some(panel) = self.panels.iter_mut().find(|panel| panel.agent) else {
            // An empty layout is malformed; validation reports it instead.
            if !self.panels.is_empty() {
                self.insert(agent_panel(0));
            }
            return;
        };
        #[cfg(feature = "containers")]
        if panel.default_container.as_deref() != Some(AGENT_CONTAINER) {
            log::warn!("restoring the Agent container of panel {:?}", panel.name);
            panel.default_container = Some(AGENT_CONTAINER.into());
        }
        #[cfg(not(feature = "containers"))]
        let _ = &mut panel.default_container;
    }

    #[cfg(feature = "containers")]
    pub(crate) fn clear_container(&mut self, id: &str) {
        for panel in self.live_and_saved_tabs_mut().filter(|panel| !panel.agent) {
            panel.clear_container(id);
        }
    }

    fn live_and_saved_tabs_mut(&mut self) -> impl Iterator<Item = &mut Panel> {
        self.panels.iter_mut().chain(
            self.auxiliary
                .iter_mut()
                .filter_map(|panel| panel.source_tabs.as_mut()),
        )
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

    #[cfg(feature = "panels")]
    pub fn find_auxiliary(&self, id: PanelId) -> Option<&AuxiliaryPanel> {
        self.auxiliary.iter().find(|panel| panel.id == id)
    }

    #[cfg(feature = "panels")]
    pub fn save_auxiliary(&mut self, mut panel: AuxiliaryPanel) -> PanelId {
        if let Some(existing) = self.auxiliary.iter_mut().find(|item| item.id == panel.id) {
            *existing = panel;
            return existing.id;
        }
        panel.id = self.next_id;
        self.next_id += 1;
        let id = panel.id;
        self.auxiliary.push(panel);
        if let Some(order) = &mut self.nav_order {
            order.push(id);
        }
        id
    }
}

#[cfg(feature = "panels")]
impl PanelLayout {
    pub fn expanded_nav_ids(&self) -> Vec<PanelId> {
        self.nav_order.clone().unwrap_or_else(|| {
            self.panels
                .iter()
                .map(|panel| panel.id)
                .chain(self.auxiliary.iter().map(|panel| panel.id))
                .collect()
        })
    }

    pub(crate) fn expand_nav_items(&self, items: Vec<NavItem>) -> Vec<NavItem> {
        let explicit: HashSet<_> = items
            .iter()
            .filter_map(|item| match item {
                NavItem::Panel(id) => Some(*id),
                _ => None,
            })
            .collect();
        let mut implicit = self
            .expanded_nav_ids()
            .into_iter()
            .filter(|id| !explicit.contains(id))
            .map(NavItem::Panel);
        let mut expanded = Vec::new();
        for item in items {
            if item == NavItem::Panels {
                expanded.extend(&mut implicit);
            } else {
                expanded.push(item);
            }
        }
        expanded
    }

    #[cfg(feature = "bookmarks")]
    fn retain_nav_order(&mut self) {
        if self.nav_order.is_none() {
            self.nav_order = Some(self.expanded_nav_ids());
        }
    }

    fn remove_from_nav_order(&mut self, id: PanelId) {
        if let Some(order) = &mut self.nav_order {
            order.retain(|&entry| entry != id);
        }
    }

    #[cfg(feature = "bookmarks")]
    pub fn replace_tabs_with_bookmarks(
        &mut self,
        id: PanelId,
        mut bookmarks: AuxiliaryPanel,
    ) -> Result<(), String> {
        let index = self.index(id).ok_or("Tab panel does not exist.")?;
        if !self.can_remove(id) {
            return Err("The Agent panel and the last tab panel cannot be converted.".into());
        }
        self.retain_nav_order();
        bookmarks.id = id;
        bookmarks.source_tabs = Some(self.panels.remove(index));
        self.auxiliary.push(bookmarks);
        Ok(())
    }

    #[cfg(feature = "bookmarks")]
    pub fn replace_bookmarks_with_tabs(&mut self, tabs: Panel) -> Result<(), String> {
        let id = tabs.id;
        let index = self
            .auxiliary
            .iter()
            .position(|panel| panel.id == id)
            .ok_or("Auxiliary panel does not exist.")?;
        self.retain_nav_order();
        let nav = self.expanded_nav_ids();
        let tabs_before = nav
            .iter()
            .take_while(|&&entry| entry != id)
            .filter(|&&entry| self.find(entry).is_some())
            .count();
        self.auxiliary.remove(index);
        self.panels.insert(tabs_before, tabs);
        Ok(())
    }

    pub fn remove_auxiliary(&mut self, id: PanelId) {
        if self.find_auxiliary(id).is_none() {
            return;
        }
        self.auxiliary.retain(|panel| panel.id != id);
        self.remove_from_nav_order(id);
        self.clear_excluded_destination(id);
    }

    /// Replaces a tab panel's settings. The Agent role and its container stay fixed.
    pub fn update(&mut self, mut panel: Panel) {
        let destination = self.panels.iter_mut().find(|entry| entry.id == panel.id);
        if let Some(destination) = destination {
            panel.agent = destination.agent;
            #[cfg(feature = "containers")]
            if panel.agent {
                panel.default_container = Some(AGENT_CONTAINER.into());
            }
            *destination = panel;
        }
    }

    /// The Agent panel and the last other tab panel cannot be removed or converted.
    pub fn can_remove(&self, id: PanelId) -> bool {
        let others = self.panels.iter().filter(|panel| !panel.agent).count();
        self.find(id).is_some_and(|panel| !panel.agent) && others > 1
    }

    pub fn insert(&mut self, mut panel: Panel) -> PanelId {
        let id = self.next_id;
        self.next_id += 1;
        panel.id = id;
        self.append_panel(panel);
        id
    }

    fn append_panel(&mut self, panel: Panel) {
        let id = panel.id;
        let last = self.panels.last().map(|panel| panel.id);
        self.panels.push(panel);
        if let Some(order) = &mut self.nav_order {
            let index = last.and_then(|last| order.iter().position(|&entry| entry == last));
            order.insert(index.map_or(0, |index| index + 1), id);
        }
    }

    pub fn remove(&mut self, id: PanelId) {
        if !self.can_remove(id) {
            return;
        }
        let Some(index) = self.index(id) else {
            return;
        };
        self.panels.remove(index);
        self.remove_from_nav_order(id);
        self.clear_excluded_destination(id);
    }

    fn clear_excluded_destination(&mut self, id: PanelId) {
        for panel in self.live_and_saved_tabs_mut() {
            if panel.move_excluded_to == Some(id) {
                panel.move_excluded_to = None;
            }
        }
    }

    fn nav_panel_ranks(&self, items: Vec<NavItem>) -> std::collections::HashMap<PanelId, usize> {
        self.expand_nav_items(items)
            .into_iter()
            .enumerate()
            .filter_map(|(index, item)| match item {
                NavItem::Panel(id) => Some((id, index)),
                _ => None,
            })
            .collect()
    }

    pub(crate) fn order_by_nav(&mut self, items: Vec<NavItem>) {
        let ranks = self.nav_panel_ranks(items);
        self.panels.sort_by_key(|panel| ranks[&panel.id]);
        self.auxiliary.sort_by_key(|panel| ranks[&panel.id]);
    }

    #[cfg(test)]
    pub fn reorder(&mut self, source: PanelId, target: PanelId) {
        let Some(from) = self.index(source) else {
            return;
        };
        let Some(to) = self.index(target) else { return };
        let panel = self.panels.remove(from);
        self.panels.insert(to, panel);
        if let Some(order) = &mut self.nav_order {
            let from = order
                .iter()
                .position(|&id| id == source)
                .expect("registered panel");
            let to = order
                .iter()
                .position(|&id| id == target)
                .expect("registered panel");
            order.remove(from);
            order.insert(to, source);
        }
    }

    fn index(&self, id: PanelId) -> Option<usize> {
        self.panels.iter().position(|panel| panel.id == id)
    }

    pub fn route_tab(
        &self,
        nav_layout: &str,
        current: PanelId,
        url: &str,
        container: Option<&str>,
        top_level: bool,
    ) -> Option<PanelId> {
        let mut rules = self.active_move_rules().peekable();
        rules.peek()?;
        let matching = rules.filter(|(_, rule)| rule.matches(url, container, top_level));
        let ranks = std::cell::LazyCell::new(|| {
            self.nav_panel_ranks(nav_items(nav_layout).expect("validated nav layout"))
        });
        let best = matching.min_by(|(left_id, left), (right_id, right)| {
            let by_specificity = right.specificity().cmp(&left.specificity());
            if by_specificity.is_eq() {
                ranks[left_id].cmp(&ranks[right_id])
            } else {
                by_specificity
            }
        });
        if let Some((id, _)) = best {
            return (id != current).then_some(id);
        }
        let panel = self.find(current)?;
        if panel.move_rules.is_empty()
            || !(url.starts_with("https://") || url.starts_with("http://"))
        {
            return None;
        }
        // An editor that was open while another window removed the panel can still name it.
        let destination = panel.move_excluded_to?;
        (destination != current && self.find(destination).is_some()).then_some(destination)
    }

    fn active_move_rules(&self) -> impl Iterator<Item = (PanelId, &MoveRule)> {
        self.panels.iter().flat_map(|panel| {
            panel
                .move_rules
                .iter()
                .filter(|rule| !rule.disabled && rule.specificity() > 0)
                .map(move |rule| (panel.id, rule))
        })
    }

    pub fn validate(&self) -> Result<(), String> {
        if self.panels.is_empty() || self.next_id == usize::MAX {
            return Err("expected at least one tab panel and a valid next ID".into());
        }
        self.validate_panel_ids()?;
        self.validate_agent_panel()?;
        self.validate_move_rules()
    }

    fn validate_agent_panel(&self) -> Result<(), String> {
        let agents: Vec<_> = self.panels.iter().filter(|panel| panel.agent).collect();
        match agents[..] {
            _ if agents.len() == self.panels.len() => Err("Keep a tab panel besides Agent.".into()),
            [panel] if panel.default_container.as_deref() == Some(AGENT_CONTAINER) => Ok(()),
            #[cfg(not(feature = "containers"))]
            [_] => Ok(()),
            #[cfg(feature = "containers")]
            [_] => Err("The Agent panel must use the Agent container.".into()),
            _ => Err("The Agent panel cannot be removed or duplicated.".into()),
        }
    }

    fn validate_panel_ids(&self) -> Result<(), String> {
        let tabs = self.panels.iter().map(|panel| (panel.id, &panel.name));
        let auxiliary = self.auxiliary.iter().map(|panel| (panel.id, &panel.name));
        let mut ids = HashSet::new();
        for (id, name) in tabs.chain(auxiliary) {
            let duplicate = !ids.insert(id);
            if id >= self.next_id || duplicate || name.trim().is_empty() {
                return Err(format!("invalid panel {name:?} (ID {id})"));
            }
        }
        if let Some(order) = &self.nav_order {
            let placed: HashSet<_> = order.iter().copied().collect();
            if placed != ids || placed.len() != order.len() {
                return Err("Navigation order must contain every panel once.".into());
            }
        }
        Ok(())
    }

    fn validate_move_rules(&self) -> Result<(), String> {
        let rules = self
            .panels
            .iter()
            .flat_map(|panel| panel.move_rules.iter().map(move |rule| (&panel.name, rule)));
        for (name, rule) in rules {
            if let Some(Err(error)) = rule_regex(&rule.url) {
                return Err(format!("Invalid URL rule for {name}: {error}"));
            }
        }
        Ok(())
    }
}

#[cfg(all(
    test,
    feature = "panels",
    feature = "containers",
    feature = "bookmarks"
))]
mod invariant_fuzz;

#[cfg(all(test, feature = "panels", feature = "bookmarks"))]
mod parser_fuzz;

#[cfg(all(test, not(feature = "panels")))]
#[test]
fn flat_tabs_have_one_list_without_panel_presets() {
    let layout = PanelLayout::default();
    assert_eq!(layout.panels(), &[Panel::default()]);
    assert!(layout.auxiliary_panels().is_empty());
}

#[cfg(all(test, feature = "panels"))]
mod tests {
    use super::{
        AuxiliaryPanel, AuxiliaryPanelKind, CustomPanelIcon, DEFAULT_NAV_LAYOUT, MoveRule,
        NewTabButton, Panel, PanelIcon, PanelLayout,
    };
    use crate::colors::ContainerColor;
    use crate::containers::AGENT_CONTAINER;

    #[cfg(feature = "containers")]
    #[test]
    fn the_agent_panel_is_added_once_and_cannot_be_removed_converted_or_rerouted() {
        let mut layout: PanelLayout = toml::from_str(
            "next_id = 3\n[[panels]]\nid = 0\nname = \"Tabs\"\n[[panels]]\nid = 2\nname = \"Work\"\n",
        )
        .unwrap();
        assert!(
            layout.validate().is_err(),
            "a saved layout without Agent is incomplete"
        );
        layout.ensure_agent_panel();
        layout.ensure_agent_panel();
        let agent = layout.agent_panel().unwrap();
        assert_eq!(agent, 3);
        assert_eq!(
            layout.panels().iter().filter(|panel| panel.agent).count(),
            1
        );
        layout.validate().unwrap();

        let mut edited = layout.find(agent).unwrap().clone();
        edited.name = "Robots".into();
        edited.agent = false;
        edited.default_container = Some("work".into());
        layout.update(edited);
        let saved = layout.find(agent).unwrap();
        assert_eq!((saved.name.as_str(), saved.agent), ("Robots", true));
        assert_eq!(saved.default_container.as_deref(), Some(AGENT_CONTAINER));
        layout.clear_container(AGENT_CONTAINER);
        assert_eq!(
            layout.find(agent).unwrap().default_container.as_deref(),
            Some(AGENT_CONTAINER)
        );

        let before = layout.clone();
        layout.remove(agent);
        #[cfg(feature = "bookmarks")]
        let bookmarks = AuxiliaryPanel::new(AuxiliaryPanelKind::Bookmarks);
        #[cfg(feature = "bookmarks")]
        assert!(
            layout
                .replace_tabs_with_bookmarks(agent, bookmarks.clone())
                .is_err()
        );
        assert_eq!(layout, before);

        // Agent never becomes the only tab panel, so ordinary tabs stay out of it.
        layout.remove(0);
        assert!(!layout.can_remove(2));
        layout.remove(2);
        #[cfg(feature = "bookmarks")]
        assert!(layout.replace_tabs_with_bookmarks(2, bookmarks).is_err());
        let ids: Vec<_> = layout.panels().iter().map(|panel| panel.id).collect();
        assert_eq!(ids, [2, agent]);
        layout.validate().unwrap();
    }

    #[test]
    fn custom_text_icons_allow_one_to_three_characters() {
        for text in ["A", "text:ab", "★★★"] {
            assert!(CustomPanelIcon::parse(text).unwrap().is_some(), "{text}");
        }
        for text in ["text:", "abcd", "text:★★★★"] {
            assert!(CustomPanelIcon::parse(text).is_err(), "{text}");
        }
    }

    #[test]
    fn auxiliary_defaults_survive_reload_and_start_with_each_policy_off() {
        let mut layout = PanelLayout::default();
        let bookmarks = layout.save_auxiliary(AuxiliaryPanel::new(AuxiliaryPanelKind::Bookmarks));
        let history = layout.save_auxiliary(AuxiliaryPanel::new(AuxiliaryPanelKind::History));
        let saved = toml::to_string(&layout).unwrap();
        let loaded: PanelLayout = toml::from_str(&saved).unwrap();
        let cases = [
            (bookmarks, "Bookmarks", PanelIcon::Bookmarks),
            (history, "History", PanelIcon::Clock),
        ];
        for (id, name, icon) in cases {
            let panel = loaded.find_auxiliary(id).unwrap();
            assert_eq!(panel.name, name);
            assert_eq!(panel.icon, icon);
            assert_eq!(panel.color, ContainerColor::Toolbar);
            assert!(!panel.locked_panel);
            assert!(!panel.temporary);
            assert!(!panel.skip_on_switching);
        }
    }

    #[cfg(feature = "bookmarks")]
    #[test]
    fn conversion_keeps_panel_identity_position_and_tab_settings_through_reload() {
        let mut layout = PanelLayout::default();
        let original = layout.find(1).unwrap().clone();
        let bookmarks = AuxiliaryPanel {
            id: usize::MAX,
            kind: AuxiliaryPanelKind::Bookmarks,
            name: "Reading".into(),
            icon: PanelIcon::Books,
            color: ContainerColor::Purple,
            root: Some(3),
            recent: false,
            auto_convert: true,
            hidden: true,
            ..AuxiliaryPanel::new(AuxiliaryPanelKind::Bookmarks)
        };
        let archive = layout.save_auxiliary(AuxiliaryPanel {
            name: "Archive".into(),
            ..bookmarks.clone()
        });
        let reference = layout.save_auxiliary(AuxiliaryPanel {
            name: "Reference".into(),
            ..bookmarks.clone()
        });
        let before = layout.expanded_nav_ids();
        layout.replace_tabs_with_bookmarks(1, bookmarks).unwrap();
        assert_eq!(layout.expanded_nav_ids(), before);
        let mut layout: PanelLayout = toml::from_str(&toml::to_string(&layout).unwrap()).unwrap();
        let stored = layout.find_auxiliary(1).unwrap();
        assert!(stored.hidden);
        assert_eq!(stored.source_tabs.as_ref(), Some(&original));
        layout
            .replace_bookmarks_with_tabs(original.clone())
            .unwrap();
        assert_eq!(layout.expanded_nav_ids(), before);
        assert_eq!(layout.find(1), Some(&original));
        assert!(layout.find_auxiliary(1).is_none());
        layout
            .replace_bookmarks_with_tabs(Panel {
                id: reference,
                name: "Reference".into(),
                ..Panel::default()
            })
            .unwrap();
        assert_eq!(layout.expanded_nav_ids(), before);
        layout.remove_auxiliary(archive);
        assert!(!layout.expanded_nav_ids().contains(&archive));
        layout.validate().unwrap();
    }

    #[cfg(feature = "bookmarks")]
    #[test]
    fn converting_a_later_tabs_panel_back_restores_its_position() {
        let mut layout = PanelLayout::default();
        let later = layout.insert(Panel::default());
        let order = |layout: &PanelLayout| layout.panels.iter().map(|p| p.id).collect::<Vec<_>>();
        let before = order(&layout);
        assert_eq!(before.last(), Some(&later));
        layout
            .replace_tabs_with_bookmarks(later, AuxiliaryPanel::new(AuxiliaryPanelKind::Bookmarks))
            .unwrap();
        let saved = layout
            .find_auxiliary(later)
            .unwrap()
            .source_tabs
            .clone()
            .unwrap();
        layout.replace_bookmarks_with_tabs(saved).unwrap();
        assert_eq!(order(&layout), before);
    }

    #[test]
    fn container_icons_resolve_by_asset_name_and_new_tab_separators_have_no_target() {
        for icon in PanelIcon::ALL.iter().copied() {
            assert_eq!(PanelIcon::container_icon(icon.asset_name()), icon);
        }
        assert_eq!(
            PanelIcon::container_icon("no-such-icon"),
            PanelIcon::Fingerprint
        );

        assert!(NewTabButton::default().is_separator());
        let url_only = NewTabButton {
            url: Some("https://example.org/".into()),
            container: None,
        };
        let container_only = NewTabButton {
            url: None,
            container: Some("work".into()),
        };
        assert!(!url_only.is_separator());
        assert!(!container_only.is_separator());
    }

    #[test]
    fn custom_panel_icons_round_trip_text_and_absolute_paths() {
        let mut layout = PanelLayout::default();
        let text = CustomPanelIcon::parse("text:R&D").unwrap();
        let local = CustomPanelIcon::parse("file:/tmp/research.svg").unwrap();
        for icon in [&text, &local] {
            layout.insert(Panel {
                custom_icon: icon.clone(),
                ..Panel::default()
            });
        }
        let encoded = toml::to_string(&layout).unwrap();
        let decoded: PanelLayout = toml::from_str(&encoded).unwrap();
        assert_eq!(decoded, layout);
        assert!(CustomPanelIcon::parse("file:relative.svg").is_err());
        assert!(CustomPanelIcon::parse("file:/tmp/research").is_err());
        assert!(CustomPanelIcon::parse("text:").is_err());
        // Three characters of any width fit; surrounding spaces are ignored.
        assert_eq!(
            CustomPanelIcon::parse("  ★日本  "),
            Ok(Some(CustomPanelIcon::Text("★日本".into())))
        );
        assert_eq!(CustomPanelIcon::parse("   "), Ok(None));
        // The editor shows each icon in a form that parses back to the same icon.
        for icon in [text, local].into_iter().flatten() {
            let value = icon.editor_value();
            assert_eq!(CustomPanelIcon::parse(&value), Ok(Some(icon)), "{value}");
        }
        let plain = CustomPanelIcon::parse("R&D").unwrap().unwrap();
        assert_eq!(plain.editor_value(), "text:R&D");
    }

    #[cfg(feature = "containers")]
    #[test]
    fn default_panels_keep_their_names_icons_colors_and_new_tab_urls() {
        let layout = PanelLayout::default();
        let panels: Vec<_> = layout
            .panels
            .iter()
            .map(|panel| {
                let url = panel.new_tab_buttons.first().and_then(|b| b.url.as_deref());
                (panel.id, panel.name.as_str(), panel.icon, panel.color, url)
            })
            .collect();
        assert_eq!(
            panels,
            [
                (0, "Tabs", PanelIcon::Search, ContainerColor::Blue, None),
                (
                    1,
                    "Reddit",
                    PanelIcon::Tabs,
                    ContainerColor::Purple,
                    Some("https://reddit.com")
                ),
                (
                    2,
                    "Youtube",
                    PanelIcon::Play,
                    ContainerColor::Red,
                    Some("https://youtube.com")
                ),
                (
                    3,
                    "Globalcomix",
                    PanelIcon::Code,
                    ContainerColor::Blue,
                    None
                ),
                (4, "Agent", PanelIcon::Robot, ContainerColor::Orange, None),
            ]
        );
        assert_eq!(layout.agent_panel(), Some(4));
        assert_eq!(
            layout.find(4).unwrap().default_container.as_deref(),
            Some(AGENT_CONTAINER)
        );
    }

    #[test]
    fn invalid_or_unclosed_regex_rules_do_not_match_as_text() {
        let rule = |url: &str| MoveRule {
            url: url.into(),
            ..MoveRule::default()
        };
        let url = "https://notes.test/(draft/";
        assert!(!rule("/(draft/").matches(url, None, true));
        assert!(rule("/notes.test").matches("https:/notes.test", None, true));
        assert!(!rule("/notes.test").matches("https://notesxtest", None, true));
    }

    #[test]
    fn move_rules_prefer_matches_and_exclude_nonmatching_web_pages() {
        let mut layout = PanelLayout::default();
        let notes = layout.insert(Panel {
            name: "Notes".into(),
            move_rules: vec![MoveRule {
                url: r"/^https:\/\/notes\.example\//".into(),
                container: Some("work".into()),
                top_level_only: true,
                ..MoveRule::default()
            }],
            move_excluded_to: Some(0),
            ..Panel::default()
        });
        let url = "https://notes.example/work";
        assert_eq!(
            layout.route_tab(DEFAULT_NAV_LAYOUT, 0, url, Some("work"), true),
            Some(notes)
        );
        assert_eq!(
            layout.route_tab(DEFAULT_NAV_LAYOUT, 0, url, Some("work"), false),
            None
        );
        assert_eq!(
            layout.route_tab(DEFAULT_NAV_LAYOUT, 0, url, None, true),
            None
        );
        assert_eq!(
            layout.route_tab(
                DEFAULT_NAV_LAYOUT,
                notes,
                "https://elsewhere.example/",
                Some("work"),
                true
            ),
            Some(0)
        );
        assert_eq!(
            layout.route_tab(DEFAULT_NAV_LAYOUT, notes, "about:blank", Some("work"), true),
            None
        );
    }

    #[test]
    fn routing_prefers_two_criteria_then_panel_order_and_ignores_disabled_rules() {
        let mut layout = PanelLayout::default();
        let url = "https://docs.example/handbook";
        let broad = layout.insert(Panel {
            move_rules: vec![MoveRule {
                url: "docs.example".into(),
                ..MoveRule::default()
            }],
            ..Panel::default()
        });
        let strict = layout.insert(Panel {
            move_rules: vec![MoveRule {
                url: "docs.example".into(),
                container: Some("work".into()),
                ..MoveRule::default()
            }],
            ..Panel::default()
        });
        let other = layout.insert(Panel {
            move_rules: vec![MoveRule {
                url: "handbook".into(),
                top_level_only: true,
                ..MoveRule::default()
            }],
            ..Panel::default()
        });
        assert_eq!(
            layout.route_tab(DEFAULT_NAV_LAYOUT, 0, url, Some("work"), true),
            Some(strict)
        );
        assert_eq!(
            layout.route_tab(DEFAULT_NAV_LAYOUT, strict, url, Some("work"), true),
            None
        );
        assert_eq!(
            layout.route_tab(DEFAULT_NAV_LAYOUT, 0, url, None, true),
            Some(broad)
        );
        let mut panel = layout.find(strict).unwrap().clone();
        panel.move_rules[0].disabled = true;
        layout.update(panel);
        let reloaded: PanelLayout = toml::from_str(&toml::to_string(&layout).unwrap()).unwrap();
        assert_eq!(
            reloaded.route_tab(DEFAULT_NAV_LAYOUT, 0, url, Some("work"), true),
            Some(broad)
        );
        layout.reorder(other, broad);
        assert_eq!(
            layout.route_tab(DEFAULT_NAV_LAYOUT, 0, url, None, true),
            Some(other)
        );
    }

    #[test]
    fn equal_rules_follow_the_navigation_layout_and_default_container_rules_match_no_container() {
        let mut layout = PanelLayout::default();
        let rule = |container: Option<&str>| MoveRule {
            container: container.map(str::to_owned),
            ..MoveRule::default()
        };
        let first = layout.insert(Panel {
            move_rules: vec![rule(Some(""))],
            ..Panel::default()
        });
        let second = layout.insert(Panel {
            move_rules: vec![rule(Some(""))],
            ..Panel::default()
        });
        let url = "https://example.test/";
        assert_eq!(
            layout.route_tab(DEFAULT_NAV_LAYOUT, 0, url, None, true),
            Some(first)
        );
        let second_first = format!("panel-{second} panels");
        assert_eq!(
            layout.route_tab(&second_first, 0, url, None, true),
            Some(second)
        );
        // A tab already in its excluded destination stays put.
        let mut panel = layout.find(0).unwrap().clone();
        panel.move_rules = vec![rule(Some("work"))];
        panel.move_excluded_to = Some(0);
        layout.update(panel);
        let mut layout_without_matches = layout.clone();
        for id in [first, second] {
            let mut panel = layout_without_matches.find(id).unwrap().clone();
            panel.move_rules.clear();
            layout_without_matches.update(panel);
        }
        assert_eq!(
            layout_without_matches.route_tab(DEFAULT_NAV_LAYOUT, 0, url, None, true),
            None
        );
    }

    #[test]
    fn validation_rejects_ids_at_next_id_and_repeated_navigation_entries() {
        let layout = PanelLayout::default();
        let saved = toml::Value::try_from(&layout).unwrap();
        let edited = |edit: &dyn Fn(&mut toml::value::Table)| {
            let mut value = saved.clone();
            edit(value.as_table_mut().unwrap());
            value.try_into::<PanelLayout>().unwrap().validate()
        };
        let top = layout.panels().iter().map(|panel| panel.id).max().unwrap();
        assert!(
            edited(&|table| {
                table.insert("next_id".into(), toml::Value::Integer(top as i64));
            })
            .is_err()
        );
        let mut order: Vec<_> = layout.expanded_nav_ids();
        order.push(order[0]);
        let order = toml::Value::try_from(order).unwrap();
        assert!(
            edited(&|table| {
                table.insert("nav_order".into(), order.clone());
            })
            .is_err()
        );
    }

    #[cfg(feature = "containers")]
    #[test]
    fn removing_a_container_keeps_url_shortcuts_and_disables_broadened_rules() {
        let mut layout = PanelLayout::default();
        let url = "https://work.example/";
        let work = Some("work".to_owned());
        let panel = layout.insert(Panel {
            default_container: work.clone(),
            drop_container: Some("other".into()),
            move_rules: vec![
                MoveRule {
                    container: work.clone(),
                    ..MoveRule::default()
                },
                MoveRule {
                    container: work.clone(),
                    url: url.into(),
                    ..MoveRule::default()
                },
            ],
            new_tab_buttons: vec![
                NewTabButton {
                    container: work.clone(),
                    ..NewTabButton::default()
                },
                NewTabButton {
                    container: work,
                    url: Some(url.into()),
                },
            ],
            ..Panel::default()
        });
        layout.clear_container("work");
        let saved = layout.find(panel).unwrap();
        assert_eq!(saved.default_container, None);
        assert_eq!(saved.drop_container.as_deref(), Some("other"));
        assert_eq!(saved.new_tab_buttons.len(), 1);
        let shortcut = &saved.new_tab_buttons[0];
        assert_eq!(shortcut.url.as_deref(), Some(url));
        assert_eq!(shortcut.container, None);
        assert_eq!(saved.move_rules.len(), 1);
        assert_eq!(saved.move_rules[0].container, None);
        assert_eq!(
            layout.route_tab(DEFAULT_NAV_LAYOUT, 0, url, None, true),
            None
        );
    }

    #[cfg(feature = "bookmarks")]
    #[cfg(feature = "containers")]
    #[test]
    fn removing_a_container_clears_settings_saved_in_a_converted_panel() {
        let mut layout = PanelLayout::default();
        let work = Some("work".to_owned());
        let url = "https://work.example/";
        let id = layout.insert(Panel {
            default_container: work.clone(),
            drop_container: work.clone(),
            move_rules: vec![MoveRule {
                container: work.clone(),
                url: url.into(),
                ..MoveRule::default()
            }],
            new_tab_buttons: vec![NewTabButton {
                container: work,
                url: Some(url.into()),
            }],
            ..Panel::default()
        });
        layout
            .replace_tabs_with_bookmarks(id, AuxiliaryPanel::new(AuxiliaryPanelKind::Bookmarks))
            .unwrap();
        layout.clear_container("work");
        let mut layout: PanelLayout = toml::from_str(&toml::to_string(&layout).unwrap()).unwrap();
        let saved = layout
            .find_auxiliary(id)
            .unwrap()
            .source_tabs
            .clone()
            .unwrap();
        layout.replace_bookmarks_with_tabs(saved).unwrap();
        let restored = layout.find(id).unwrap();
        assert_eq!(restored.default_container, None);
        assert_eq!(restored.drop_container, None);
        assert_eq!(restored.move_rules.len(), 1);
        assert!(restored.move_rules[0].disabled);
        assert_eq!(restored.move_rules[0].container, None);
        assert_eq!(restored.new_tab_buttons.len(), 1);
        assert_eq!(restored.new_tab_buttons[0].url.as_deref(), Some(url));
        assert_eq!(restored.new_tab_buttons[0].container, None);
    }

    #[cfg(feature = "bookmarks")]
    #[test]
    fn removing_a_panel_clears_excluded_destinations_in_live_and_converted_panels() {
        for convert_destination in [false, true] {
            let mut layout = PanelLayout::default();
            let destination = layout.insert(Panel::default());
            let dependent = Panel {
                move_excluded_to: Some(destination),
                ..Panel::default()
            };
            let live = layout.insert(dependent.clone());
            let converted = layout.insert(dependent);
            let unrelated = layout.insert(Panel {
                move_excluded_to: Some(live),
                ..Panel::default()
            });
            layout
                .replace_tabs_with_bookmarks(
                    converted,
                    AuxiliaryPanel::new(AuxiliaryPanelKind::Bookmarks),
                )
                .unwrap();
            if convert_destination {
                layout
                    .replace_tabs_with_bookmarks(
                        destination,
                        AuxiliaryPanel::new(AuxiliaryPanelKind::Bookmarks),
                    )
                    .unwrap();
                assert_eq!(
                    layout.find(live).unwrap().move_excluded_to,
                    Some(destination)
                );
                layout.remove_auxiliary(destination);
            } else {
                layout.remove(destination);
            }
            let mut layout: PanelLayout =
                toml::from_str(&toml::to_string(&layout).unwrap()).unwrap();
            let saved = layout
                .find_auxiliary(converted)
                .unwrap()
                .source_tabs
                .clone()
                .unwrap();
            layout.replace_bookmarks_with_tabs(saved).unwrap();
            for id in [live, converted] {
                assert_eq!(layout.find(id).unwrap().move_excluded_to, None);
            }
            assert_eq!(layout.find(unrelated).unwrap().move_excluded_to, Some(live));
        }
    }

    #[cfg(feature = "bookmarks")]
    #[test]
    fn removing_a_converted_panel_as_tabs_keeps_its_navigation_and_routes() {
        let mut layout = PanelLayout::default();
        let dependent = layout.insert(Panel {
            move_excluded_to: Some(1),
            ..Panel::default()
        });
        layout
            .replace_tabs_with_bookmarks(1, AuxiliaryPanel::new(AuxiliaryPanelKind::Bookmarks))
            .unwrap();
        let before = layout.clone();
        layout.remove(1);
        assert_eq!(layout.expanded_nav_ids(), before.expanded_nav_ids());
        assert_eq!(layout.find(dependent).unwrap().move_excluded_to, Some(1));
        assert_eq!(layout, before);
        layout.validate().unwrap();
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
            [0, id, 1, 2, 3, 4]
        );
        assert_eq!(layout.find(id).unwrap().name, "Research");
        layout.remove(id);
        assert!(layout.find(id).is_none());
        assert_ne!(layout.insert(Panel::default()), id);
        layout.validate().unwrap();
    }

    #[test]
    fn saving_a_known_auxiliary_panel_replaces_it_in_place() {
        let mut layout = PanelLayout::default();
        let id = layout.save_auxiliary(AuxiliaryPanel::new(AuxiliaryPanelKind::Bookmarks));
        let mut renamed = layout.find_auxiliary(id).unwrap().clone();
        renamed.name = "Reading".into();
        assert_eq!(layout.save_auxiliary(renamed), id);
        assert_eq!(layout.auxiliary_panels().len(), 1);
        assert_eq!(layout.find_auxiliary(id).unwrap().name, "Reading");
    }

    #[test]
    fn removing_a_tab_panel_id_as_auxiliary_changes_nothing() {
        let mut layout = PanelLayout::default();
        let mut tabs = layout.find(0).unwrap().clone();
        tabs.move_excluded_to = Some(1);
        layout.update(tabs);
        let before = layout.clone();
        layout.remove_auxiliary(1);
        assert_eq!(layout, before);
    }

    #[cfg(feature = "bookmarks")]
    #[test]
    fn new_tab_panels_join_the_saved_order_after_the_last_tab_panel() {
        let mut layout = PanelLayout::default();
        let bookmarks = layout.save_auxiliary(AuxiliaryPanel::new(AuxiliaryPanelKind::Bookmarks));
        let history = AuxiliaryPanel::new(AuxiliaryPanelKind::History);
        layout.replace_tabs_with_bookmarks(1, history).unwrap();
        let added = layout.insert(Panel::default());
        assert_eq!(layout.expanded_nav_ids(), [0, 1, 2, 3, 4, added, bookmarks]);
    }

    #[test]
    fn excluded_tabs_move_only_while_their_panel_has_rules_and_some_rule_is_active() {
        let mut layout = PanelLayout::default();
        let rule = |url: &str, disabled| MoveRule {
            url: url.into(),
            disabled,
            ..MoveRule::default()
        };
        let mut tabs = layout.find(0).unwrap().clone();
        tabs.move_excluded_to = Some(2);
        tabs.move_rules = vec![rule("/^https:\\/\\/a\\.test/", true), rule("", false)];
        layout.update(tabs.clone());
        let url = "https://b.test/";
        let route = |layout: &PanelLayout| layout.route_tab(DEFAULT_NAV_LAYOUT, 0, url, None, true);
        assert_eq!(route(&layout), None);

        let mut reddit = layout.find(1).unwrap().clone();
        reddit.move_rules = vec![rule("c.test", false)];
        layout.update(reddit);
        assert_eq!(route(&layout), Some(2));

        let mut stale = layout.clone();
        stale.remove(2);
        stale.update(tabs.clone());
        assert_eq!(route(&stale), None);

        tabs.move_rules.clear();
        layout.update(tabs);
        assert_eq!(route(&layout), None);
    }

    #[test]
    fn validation_rejects_blank_names() {
        let mut blank = PanelLayout::default();
        blank.insert(Panel {
            name: "  ".into(),
            ..Panel::default()
        });
        assert!(blank.validate().is_err());
    }
}
