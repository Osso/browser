//! Converts Sidebery's exported (not minified) snapshot JSON.

use std::collections::{HashMap, HashSet};

use anyhow::{Context as _, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use chrono::DateTime;
use serde::Deserialize;
use url::Url;

use super::{Identity, Snapshot, TabKey};
use crate::containers::ContainerColor;
use crate::panel_layout::{Panel, PanelIcon};
use crate::session::{PanelSession, TabId, TabSession, WindowSession, session_panel_key};

const TABS_PANEL: u8 = 2;
const NO_PANEL: &str = "-1";
const GLOBAL_PINNED: &str = "global_pinned";

#[derive(Deserialize)]
#[serde(untagged)]
enum Id {
    Name(String),
    Number(i64),
}

impl Id {
    fn key(&self) -> String {
        match self {
            Self::Name(key) => key.clone(),
            Self::Number(number) => number.to_string(),
        }
    }
}

#[derive(Deserialize)]
pub(super) struct Export {
    id: Id,
    time: i64,
    containers: HashMap<String, ExportContainer>,
    sidebar: ExportSidebar,
    tabs: Vec<Vec<Vec<ExportTab>>>,
}

#[derive(Deserialize)]
struct ExportContainer {
    name: String,
    color: String,
    icon: String,
}

#[derive(Deserialize)]
struct ExportSidebar {
    nav: Vec<Id>,
    panels: HashMap<String, ExportPanel>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportPanel {
    #[serde(rename = "type")]
    kind: u8,
    name: String,
    color: String,
    #[serde(default, rename = "iconSVG")]
    icon_svg: String,
    new_tab_ctx: Option<String>,
    drop_tab_ctx: Option<String>,
    #[serde(default)]
    locked_panel: bool,
    #[serde(default)]
    skip_on_switching: bool,
    #[serde(default)]
    no_empty: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ExportTab {
    url: String,
    title: String,
    panel_id: Id,
    #[serde(default)]
    lvl: usize,
    #[serde(default)]
    pinned: bool,
    #[serde(default)]
    folded: bool,
    #[serde(default, rename = "priv")]
    private: bool,
    container_id: Option<String>,
    custom_title: Option<String>,
    custom_color: Option<String>,
}

impl Export {
    pub(super) fn convert(self) -> Result<Snapshot> {
        ensure!(!self.id.key().is_empty(), "Sidebery snapshot has no ID");
        let created =
            DateTime::from_timestamp_millis(self.time).context("Invalid Sidebery snapshot date")?;
        let (mut panels, panel_keys) = self.sidebar.convert();
        if panels.is_empty() {
            panels.push(Panel::default());
        }
        let mut snapshot =
            Snapshot::new(created, false, panels, identities(self.containers), vec![]);
        snapshot.sidebery_import = true;
        for (index, tree) in self.tabs.into_iter().enumerate() {
            let mut input = WindowImport {
                snapshot: &mut snapshot,
                index,
                panel_keys: &panel_keys,
            };
            let window = input.convert(tree)?;
            snapshot.windows.push(window);
        }
        Ok(snapshot)
    }
}

impl ExportSidebar {
    fn convert(self) -> (Vec<Panel>, HashMap<String, String>) {
        let mut seen = HashSet::new();
        let ordered = self.nav.into_iter().map(|id| id.key());
        let mut keys = HashMap::new();
        let panels = ordered
            .filter(|key| seen.insert(key.clone()))
            .filter_map(|key| {
                let panel = self
                    .panels
                    .get(&key)
                    .filter(|panel| panel.kind == TABS_PANEL)?;
                Some((key, panel))
            });
        let mut result = Vec::new();
        for (key, panel) in panels {
            let id = result.len();
            result.push(panel.convert(id));
            keys.insert(key, session_panel_key(id));
        }
        (result, keys)
    }
}

impl ExportPanel {
    fn convert(&self, id: usize) -> Panel {
        Panel {
            id,
            name: self.name.clone(),
            icon: panel_icon(&self.icon_svg),
            color: container_color(&self.color),
            default_container: self.new_tab_ctx.clone().filter(|id| is_named_container(id)),
            drop_container: self
                .drop_tab_ctx
                .clone()
                .filter(|id| is_named_container(id)),
            locked_panel: self.locked_panel,
            skip_on_switching: self.skip_on_switching,
            no_empty: self.no_empty,
            ..Panel::default()
        }
    }
}

fn panel_icon(icon_svg: &str) -> PanelIcon {
    // Sidebery's outlined circle (circle-o.svg) has the ID `icon_circle`; `circle` is filled.
    let name = match icon_svg {
        "icon_circle" => "circle-o",
        other => other.strip_prefix("icon_").unwrap_or(other),
    };
    PanelIcon::ALL
        .iter()
        .copied()
        .find(|icon| icon.asset_name() == name)
        .unwrap_or_default()
}

struct WindowImport<'a> {
    snapshot: &'a mut Snapshot,
    index: usize,
    panel_keys: &'a HashMap<String, String>,
}

impl WindowImport<'_> {
    fn convert(&mut self, groups: Vec<Vec<ExportTab>>) -> Result<WindowSession> {
        let default = session_panel_key(self.snapshot.panels[0].id);
        let mut tabs = Vec::new();
        let mut ancestors = Vec::new();
        for group in groups {
            ancestors.clear();
            for item in group {
                let id = tabs.len() as TabId + 1;
                tabs.push(self.convert_tab(item, id, &default, &mut ancestors)?);
            }
        }
        let first = tabs
            .first()
            .context("Sidebery snapshot has an empty window")?;
        let active_panel = first.panel.clone();
        let panels = self
            .snapshot
            .panels
            .iter()
            .map(|panel| PanelSession {
                id: session_panel_key(panel.id),
                active_tab: None,
                hidden: false,
            })
            .collect();
        Ok(WindowSession {
            active_tab: Some(first.id),
            active_panel,
            tabs,
            panels,
        })
    }

    fn convert_tab(
        &mut self,
        item: ExportTab,
        id: TabId,
        default: &str,
        ancestors: &mut Vec<TabId>,
    ) -> Result<TabSession> {
        let foreign_panel = item.panel_id.key();
        if item.pinned && matches!(foreign_panel.as_str(), NO_PANEL | GLOBAL_PINNED) {
            self.snapshot.global_pins.insert(TabKey(self.index, id));
        }
        if item.private {
            self.snapshot.private_windows.insert(self.index);
        }
        let panel = self
            .panel_keys
            .get(&foreign_panel)
            .map_or(default, String::as_str);
        let parent = find_parent(ancestors, item.lvl, id);
        item.into_session(id, panel, parent)
    }
}

impl ExportTab {
    fn into_session(self, id: TabId, panel: &str, parent: Option<TabId>) -> Result<TabSession> {
        Ok(TabSession {
            id,
            panel: panel.into(),
            parent,
            pinned: self.pinned,
            folded: self.folded,
            url: convert_url(self.url)?,
            title: self.title,
            container: self.container_id.filter(|id| is_named_container(id)),
            custom_title: self.custom_title,
            color: self.custom_color.as_deref().and_then(tab_color),
            ..TabSession::default()
        })
    }
}

fn find_parent(ancestors: &mut Vec<TabId>, level: usize, id: TabId) -> Option<TabId> {
    ancestors.truncate(level);
    let parent = (level > 0 && ancestors.len() == level).then(|| ancestors[level - 1]);
    if parent.is_none() {
        ancestors.clear();
    }
    ancestors.push(id);
    parent
}

fn convert_url(url: String) -> Result<String> {
    let Ok(parsed) = Url::parse(&url) else {
        return Ok(url);
    };
    if parsed.scheme() != "moz-extension" {
        return Ok(url);
    }
    match parsed.path() {
        "/sidebery/group.html" => Ok("about:group".into()),
        "/sidebery/url.html" => decode_placeholder(
            parsed
                .fragment()
                .context("Sidebery placeholder has no URL")?,
        ),
        _ => Ok(url),
    }
}

fn decode_placeholder(data: &str) -> Result<String> {
    ensure!(!data.is_empty(), "Sidebery placeholder has no URL");
    if let Some(encoded) = data.strip_prefix('_') {
        #[derive(Deserialize)]
        struct Placeholder {
            url: String,
        }
        let decoded: Placeholder = serde_json::from_slice(&STANDARD.decode(encoded)?)?;
        return Ok(decoded.url);
    }
    if data.starts_with("%5B") {
        let (url, _title): (String, String) = serde_json::from_str(&urlencoding::decode(data)?)?;
        return Ok(url);
    }
    Ok(data.to_owned())
}

fn identities(containers: HashMap<String, ExportContainer>) -> Vec<Identity> {
    let mut identities: Vec<_> = containers
        .into_iter()
        .filter(|(id, _)| is_named_container(id))
        .map(|(id, container)| Identity {
            id,
            name: container.name,
            color: container_color(&container.color),
            icon: container.icon,
        })
        .collect();
    identities.sort_by(|left, right| left.id.cmp(&right.id));
    identities
}

fn is_named_container(id: &str) -> bool {
    !matches!(id, "" | "none" | "firefox-default" | "firefox-private")
}

fn container_color(value: &str) -> ContainerColor {
    use ContainerColor::{Blue, Green, Orange, Pink, Purple, Red, Toolbar, Turquoise, Yellow};
    match value {
        "blue" => Blue,
        "turquoise" | "cyan" => Turquoise,
        "green" => Green,
        "yellow" => Yellow,
        "orange" => Orange,
        "red" => Red,
        "pink" => Pink,
        "purple" => Purple,
        _ => Toolbar,
    }
}

fn tab_color(value: &str) -> Option<u32> {
    const SIDE_BERY_COLORS: &[(&str, u32)] = &[
        ("blue", 0x37adff),
        ("turquoise", 0x00c79a),
        ("green", 0x51cd00),
        ("yellow", 0xffcb00),
        ("orange", 0xff9f00),
        ("red", 0xff613d),
        ("pink", 0xff4bda),
        ("purple", 0xaf51f5),
        ("toolbar", 0x686868),
    ];
    let name = match value {
        "cyan" => "turquoise",
        "gray" => "toolbar",
        _ => value,
    };
    SIDE_BERY_COLORS
        .iter()
        .find_map(|&(label, color)| (label == name).then_some(color))
}

#[cfg(test)]
mod tests {
    use super::{container_color, tab_color};
    use crate::containers::ContainerColor;

    #[test]
    fn container_colors_map_sidebery_names_and_fall_back_to_toolbar() {
        assert_eq!(container_color("blue"), ContainerColor::Blue);
        assert_eq!(container_color("purple"), ContainerColor::Purple);
        assert_eq!(container_color("cyan"), ContainerColor::Turquoise);
        assert_eq!(container_color("magenta"), ContainerColor::Toolbar);
    }

    #[test]
    fn custom_tab_colors_use_sidebery_palette_values() {
        let colors = [
            "blue",
            "turquoise",
            "cyan",
            "green",
            "yellow",
            "orange",
            "red",
            "pink",
            "purple",
            "toolbar",
            "gray",
            "Blue",
            "",
        ]
        .map(tab_color);
        assert_eq!(
            colors,
            [
                Some(0x37adff),
                Some(0x00c79a),
                Some(0x00c79a),
                Some(0x51cd00),
                Some(0xffcb00),
                Some(0xff9f00),
                Some(0xff613d),
                Some(0xff4bda),
                Some(0xaf51f5),
                Some(0x686868),
                Some(0x686868),
                None,
                None,
            ]
        );
    }
}
