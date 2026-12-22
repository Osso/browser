//! Browser preferences stored as flat, quoted dotted TOML keys in `prefs.toml`.
//! Only values that differ from their registry defaults are written.

use std::collections::BTreeMap;
use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) mod menu;
mod mouse;
mod shortcuts;
pub(crate) use shortcuts::shortcut_for_event;

#[cfg(feature = "panels")]
use crate::panel_layout::Panel;
use crate::panel_layout::PanelLayout;
#[cfg(feature = "panels")]
use crate::panel_layout::{DEFAULT_NAV_LAYOUT, nav_items};
#[cfg(feature = "panels")]
use crate::tabs::PanelId;

#[cfg(feature = "panels")]
const NAV_LAYOUT: &str = "sidebar.nav_layout";

const PANEL_LAYOUT: &str = "panel_layout";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrefValue {
    Bool(bool),
    Int(i64),
    Str(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PrefKind {
    Bool,
    Int { min: i64, max: i64 },
    Choice(&'static [&'static str]),
    String,
    Shortcut,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PrefValueRef {
    Bool(bool),
    Int(i64),
    Str(&'static str),
}

impl PrefValueRef {
    fn to_value(self) -> PrefValue {
        match self {
            Self::Bool(value) => PrefValue::Bool(value),
            Self::Int(value) => PrefValue::Int(value),
            Self::Str(value) => PrefValue::Str(value.to_owned()),
        }
    }
}

const SEARCH_ENGINES: &[&str] = &["b", "g", "y", "a", "d", "w"];
#[cfg(feature = "history")]
const HISTORY_POSITIONS: &[&str] = &["default", "after"];
mod tab_prefs;

// Same order as the sidebar panels.
#[cfg(feature = "containers")]
pub const PANEL_CONTAINER_PREFS: [&str; 4] = [
    "panels.tabs.default_container",
    "panels.reddit.default_container",
    "panels.youtube.default_container",
    "panels.globalcomix.default_container",
];

struct PrefEntry {
    name: &'static str,
    kind: PrefKind,
    default: PrefValueRef,
    description: &'static str,
}

const fn boolean(name: &'static str, default: bool, description: &'static str) -> PrefEntry {
    PrefEntry {
        name,
        kind: PrefKind::Bool,
        default: PrefValueRef::Bool(default),
        description,
    }
}

const fn integer(
    name: &'static str,
    default: i64,
    min: i64,
    max: i64,
    description: &'static str,
) -> PrefEntry {
    PrefEntry {
        name,
        kind: PrefKind::Int { min, max },
        default: PrefValueRef::Int(default),
        description,
    }
}

const fn choice(
    name: &'static str,
    default: &'static str,
    options: &'static [&'static str],
    description: &'static str,
) -> PrefEntry {
    PrefEntry {
        name,
        kind: PrefKind::Choice(options),
        default: PrefValueRef::Str(default),
        description,
    }
}

const fn text(name: &'static str, default: &'static str, description: &'static str) -> PrefEntry {
    PrefEntry {
        name,
        kind: PrefKind::String,
        default: PrefValueRef::Str(default),
        description,
    }
}

#[cfg(feature = "containers")]
const fn panel_container_pref(name: &'static str) -> PrefEntry {
    text(
        name,
        "",
        "Container ID from containers.toml for new tabs in this panel. Empty means no container.",
    )
}

#[path = "browser/appearance_prefs.rs"]
pub(crate) mod appearance;
#[cfg(feature = "bookmarks")]
mod bookmarks;

static PREFS: &[PrefEntry] = &[
    #[cfg(feature = "containers")]
    panel_container_pref(PANEL_CONTAINER_PREFS[0]),
    #[cfg(feature = "containers")]
    panel_container_pref(PANEL_CONTAINER_PREFS[1]),
    #[cfg(feature = "containers")]
    panel_container_pref(PANEL_CONTAINER_PREFS[2]),
    #[cfg(feature = "containers")]
    panel_container_pref(PANEL_CONTAINER_PREFS[3]),
    #[cfg(feature = "history")]
    boolean(
        "history.enabled",
        true,
        "Record page visits in browsing history.",
    ),
    #[cfg(feature = "history")]
    choice(
        "history.left_click_action",
        "open_in_act",
        &["open_in_act", "open_in_new"],
        "Open a history visit in the current tab or a new tab.",
    ),
    #[cfg(feature = "history")]
    boolean(
        "history.left_click_activate",
        false,
        "Activate the new tab when left-click opens a history visit in a new tab.",
    ),
    #[cfg(feature = "history")]
    choice(
        "history.left_click_position",
        "default",
        HISTORY_POSITIONS,
        "Use the panel default or open after the active tab's branch.",
    ),
    #[cfg(feature = "history")]
    choice(
        "history.middle_click_action",
        "open_in_new",
        &["open_in_new", "forget_visit"],
        "Open a history visit in a new tab or delete that visit.",
    ),
    #[cfg(feature = "history")]
    boolean(
        "history.middle_click_activate",
        false,
        "Activate the new tab when middle-click opens a history visit.",
    ),
    #[cfg(feature = "history")]
    choice(
        "history.middle_click_position",
        "default",
        HISTORY_POSITIONS,
        "Use the panel default or open after the active tab's branch.",
    ),
    #[cfg(feature = "history")]
    integer(
        "history.title_update_interval_ms",
        1_100,
        0,
        60_000,
        "Batch title changes in the history panel. Set 0 for immediate updates.",
    ),
    #[cfg(feature = "history")]
    integer(
        "history.suggestions",
        8,
        0,
        20,
        "Maximum number of history suggestions in the address bar; 0 disables them.",
    ),
    #[cfg(feature = "panels")]
    boolean(
        "omnibox.switch_to_panel",
        true,
        "Offer Switch to panel actions after the equals sign in the address field.",
    ),
    #[cfg(feature = "panels")]
    text(
        "omnibox.switch_to_panel_prefix",
        "",
        "Optional prefix after the equals sign for Switch to panel queries.",
    ),
    #[cfg(feature = "panels")]
    boolean(
        "omnibox.move_to_panel",
        true,
        "Offer Move tab to panel actions after the equals sign in the address field.",
    ),
    #[cfg(feature = "panels")]
    text(
        "omnibox.move_to_panel_prefix",
        "",
        "Optional prefix after the equals sign for Move tab to panel queries.",
    ),
    #[cfg(feature = "containers")]
    boolean(
        "omnibox.reopen_in_container",
        true,
        "Offer Reopen tab in container commands after the equals sign.",
    ),
    #[cfg(feature = "containers")]
    text(
        "omnibox.reopen_in_container_prefix",
        "",
        "Optional prefix for Reopen tab in container commands.",
    ),
    boolean(
        "omnibox.move_to_group",
        true,
        "Offer Move tab to group commands after the equals sign.",
    ),
    text(
        "omnibox.move_to_group_prefix",
        "",
        "Optional prefix for Move tab to group commands.",
    ),
    #[cfg(feature = "containers")]
    boolean(
        "containers.sort_by_name",
        false,
        "Sort container choices alphabetically instead of in creation order.",
    ),
    #[cfg(feature = "containers")]
    boolean(
        "tabs.reopen_new_tab_in_container",
        false,
        "Apply the panel container when a blank new tab makes its first web request.",
    ),
    boolean(
        "tabs.follow_automatic_move",
        true,
        "Switch to the destination panel when a rule moves the active tab.",
    ),
    boolean(
        "privacy.tracking_prevention",
        true,
        "Enable WebKit Intelligent Tracking Prevention for each session.",
    ),
    choice(
        "search.default_engine",
        "b",
        SEARCH_ENGINES,
        "Search-engine shortcut used for searches without an explicit shortcut.",
    ),
    choice(
        "search.bar_mode",
        "dynamic",
        &["dynamic", "static", "none"],
        "Sidebar search bar: show on Ctrl+F, always show, or disable.",
    ),
    choice(
        "search.panel_switch",
        "same_type",
        &["same_type", "any", "none"],
        "Keep the sidebar query when switching to same-type panels, any panel, or no other panel.",
    ),
    boolean(
        "search.tab_switch",
        false,
        "Keep searching after activating a tab result.",
    ),
    integer(
        "search.input_timeout",
        300,
        0,
        1500,
        "Milliseconds to wait after typing before updating sidebar results; 0 updates immediately.",
    ),
    #[cfg(feature = "bookmarks")]
    text(
        "search.bookmarks_shortcut",
        "",
        "While searching, switch to or from Bookmarks (for example Ctrl+B); empty disables the shortcut.",
    ),
    #[cfg(feature = "history")]
    text(
        "search.history_shortcut",
        "",
        "While searching, switch to or from History (for example Ctrl+H); empty disables the shortcut.",
    ),
    boolean(
        "search.menu_trigger",
        false,
        "Keep searching after a result menu action.",
    ),
    #[cfg(feature = "history")]
    boolean(
        "sidebar.history_subpanel",
        true,
        "Legacy setting. The History launcher no longer duplicates itself in the hidden panels menu.",
    ),
    boolean(
        "session.restore",
        true,
        "Save open tabs and restore them the next time the browser starts.",
    ),
    #[cfg(feature = "panels")]
    boolean(
        "sidebar.hide_empty_panels",
        true,
        "Hide sidebar panels that have no tabs.",
    ),
    #[cfg(feature = "panels")]
    choice(
        "sidebar.nav_mode",
        "horizontal",
        &["horizontal", "vertical", "hidden"],
        "Position of the panel navigation bar.",
    ),
    #[cfg(feature = "panels")]
    choice(
        "sidebar.nav_side",
        "left",
        &["left", "right"],
        "Side of the sidebar used by vertical panel navigation.",
    ),
    #[cfg(feature = "bookmarks")]
    choice(
        "sidebar.active_bookmarks_click",
        "none",
        &["none", "scroll"],
        "Action for clicking the active Bookmarks panel again.",
    ),
    #[cfg(feature = "panels")]
    boolean(
        "sidebar.hide_unloaded_panels",
        false,
        "Move panels that contain only unloaded tabs to the hidden panels picker.",
    ),
    boolean(
        "tabs.show_new_tab_buttons",
        true,
        "Show the sidebar new-tab button and shortcuts.",
    ),
    choice(
        "tabs.new_tab_bar_position",
        "after_tabs",
        &["after_tabs", "bottom"],
        "Place the new-tab bar after the tabs or at the bottom of the sidebar.",
    ),
    #[cfg(feature = "panels")]
    boolean(
        "sidebar.nav_inline",
        true,
        "Keep sidebar navigation on one row and put overflow in the picker.",
    ),
    #[cfg(feature = "panels")]
    boolean(
        "sidebar.nav_counts",
        true,
        "Show nonzero tab counts on panel buttons.",
    ),
    #[cfg(feature = "panels")]
    boolean(
        "sidebar.skip_empty_panels",
        false,
        "Skip empty panels when cycling with the wheel.",
    ),
    #[cfg(feature = "bookmarks")]
    boolean(
        "sidebar.subpanel_bookmarks",
        true,
        "Show Bookmarks in the sidebar footer unless it is in the navigation layout.",
    ),
    #[cfg(feature = "history")]
    boolean(
        "sidebar.subpanel_history",
        true,
        "Show History in the sidebar footer unless it is in the navigation layout.",
    ),
    #[cfg(feature = "panels")]
    boolean(
        "sidebar.subpanel_recently_closed",
        true,
        "Show Recently closed in the sidebar footer unless it is in the navigation layout.",
    ),
    #[cfg(feature = "panels")]
    text(
        NAV_LAYOUT,
        DEFAULT_NAV_LAYOUT,
        #[cfg(feature = "history")]
        "Space-separated navigation items: panels, add_tp, settings, search, bookmarks, history, recently_closed, remute_audio_tabs, collapse, expand, sp-0 (spacer) or sd-0 (delimiter).",
        #[cfg(not(feature = "history"))]
        "Space-separated navigation items: panels, add_tp, settings, search, bookmarks, recently_closed, remute_audio_tabs, collapse, expand, sp-0 (spacer) or sd-0 (delimiter).",
    ),
    #[cfg(feature = "panels")]
    boolean(
        "sidebar.wheel_switches_panels",
        false,
        "Switch sidebar panels when the pointer wheel is used over the panel bar.",
    ),
    boolean(
        "windows.update_sidebar_title",
        true,
        "Show the active sidebar panel in the window title.",
    ),
    boolean(
        "windows.mark_window",
        false,
        "Add a prefix to the window title.",
    ),
    text(
        "windows.title_prefix",
        "[Sidebery] ",
        "Window title prefix. %PN is replaced by the active panel name.",
    ),
    boolean(
        "windows.picker_previews",
        false,
        "Show screenshots of active pages in the window picker.",
    ),
];

#[derive(Clone, Debug)]
pub struct PrefRow {
    pub name: &'static str,
    pub kind: PrefKind,
    pub kind_label: &'static str,
    pub value_text: String,
    pub modified: bool,
    pub description: &'static str,
}

#[derive(Debug)]
pub struct Prefs {
    path: PathBuf,
    modified: BTreeMap<String, PrefValue>,
    defaults: BTreeMap<String, PrefValue>,
    panel_layout: PanelLayout,
}

impl Prefs {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref().to_path_buf();
        let contents = match fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(format!("read {}: {error}", path.display())),
        };
        let (modified, panel_layout) = parse_preferences(&contents, &path)?;
        Ok(Self {
            path,
            modified,
            defaults: default_values(),
            panel_layout,
        })
    }

    pub fn default_path() -> PathBuf {
        crate::session::xdg_base(
            env::var_os("XDG_CONFIG_HOME"),
            env::var_os("HOME"),
            ".config",
        )
        .unwrap_or_else(|| PathBuf::from("./.config"))
        .join(crate::APP_ID)
        .join("prefs.toml")
    }

    pub fn get(&self, name: &str) -> &PrefValue {
        self.modified
            .get(name)
            .or_else(|| find_pref(name).map(|_| self.default_value(name)))
            .unwrap_or_else(|| panic!("unregistered preference: {name}"))
    }

    pub fn bool(&self, name: &str) -> bool {
        if !cfg!(feature = "panels") && name == "tabs.tree" {
            return false;
        }
        match self.get(name) {
            PrefValue::Bool(value) => *value,
            _ => panic!("preference {name} is not boolean"),
        }
    }

    pub fn int(&self, name: &str) -> i64 {
        match self.get(name) {
            PrefValue::Int(value) => *value,
            _ => panic!("preference {name} is not an integer"),
        }
    }

    pub fn str(&self, name: &str) -> &str {
        match self.get(name) {
            PrefValue::Str(value) => value,
            _ => panic!("preference {name} is not a string"),
        }
    }

    pub fn is_modified(&self, name: &str) -> bool {
        if find_pref(name).is_none() {
            panic!("unregistered preference: {name}");
        }
        self.modified.contains_key(name)
    }

    pub fn set(&mut self, name: &str, value: PrefValue) -> Result<(), String> {
        let pref = find_pref(name).ok_or_else(|| format!("unregistered preference: {name}"))?;
        let value = normalize_value(pref, value)?;
        let mut modified = self.modified.clone();
        if value == pref.default.to_value() {
            modified.remove(name);
        } else {
            modified.insert(name.to_owned(), value);
        }
        shortcuts::validate_bindings(&modified)?;
        write_preferences(&self.path, &modified, &self.panel_layout)?;
        self.modified = modified;
        Ok(())
    }

    pub fn reset(&mut self, name: &str) -> Result<(), String> {
        find_pref(name).ok_or_else(|| format!("unregistered preference: {name}"))?;
        let mut modified = self.modified.clone();
        modified.remove(name);
        shortcuts::validate_bindings(&modified)?;
        write_preferences(&self.path, &modified, &self.panel_layout)?;
        self.modified = modified;
        Ok(())
    }

    pub fn panel_layout(&self) -> &PanelLayout {
        &self.panel_layout
    }

    #[cfg(feature = "panels")]
    pub fn save_panel_layout(&mut self, layout: PanelLayout) -> Result<(), String> {
        layout.validate()?;
        write_preferences(&self.path, &self.modified, &layout)?;
        self.panel_layout = layout;
        Ok(())
    }

    #[cfg(feature = "panels")]
    pub(crate) fn save_nav_order(&mut self, tokens: String) -> Result<(), String> {
        let items = nav_items(&tokens)?;
        let mut layout = self.panel_layout.clone();
        layout.order_by_nav(items);
        let mut values = self.modified.clone();
        if tokens == DEFAULT_NAV_LAYOUT {
            values.remove(NAV_LAYOUT);
        } else {
            values.insert(NAV_LAYOUT.into(), PrefValue::Str(tokens));
        }
        write_preferences(&self.path, &values, &layout)?;
        self.panel_layout = layout;
        self.modified = values;
        Ok(())
    }

    #[cfg(feature = "panels")]
    pub(crate) fn route_tab(
        &self,
        current: PanelId,
        url: &str,
        #[cfg(feature = "containers")] container: Option<&str>,
        #[cfg(not(feature = "containers"))] _container: Option<&str>,
        top_level: bool,
    ) -> Option<PanelId> {
        #[cfg(not(feature = "containers"))]
        let container = None::<&str>;
        self.panel_layout
            .route_tab(self.str(NAV_LAYOUT), current, url, container, top_level)
    }

    #[cfg(feature = "containers")]
    pub(crate) fn clear_panel_container(&mut self, id: &str) -> Result<(), String> {
        let mut layout = self.panel_layout.clone();
        layout.clear_container(id);
        let mut values = self.modified.clone();
        for key in PANEL_CONTAINER_PREFS {
            if self.str(key) == id {
                values.remove(key);
            }
        }
        write_preferences(&self.path, &values, &layout)?;
        self.modified = values;
        self.panel_layout = layout;
        Ok(())
    }

    #[cfg(feature = "panels")]
    pub fn save_panel_definition(&mut self, mut panel: Panel) -> Result<(), String> {
        if self.panel_layout.find(panel.id).is_none() {
            return Err("This panel no longer exists.".into());
        }
        #[cfg(feature = "containers")]
        let mut values = self.modified.clone();
        #[cfg(not(feature = "containers"))]
        let values = self.modified.clone();
        #[cfg(feature = "containers")]
        if let Some(&key) = PANEL_CONTAINER_PREFS.get(panel.id) {
            match panel.default_container.take() {
                Some(container) => {
                    values.insert(key.into(), PrefValue::Str(container));
                }
                None => {
                    values.remove(key);
                }
            }
        }
        #[cfg(not(feature = "containers"))]
        let _ = &mut panel.default_container;
        let mut layout = self.panel_layout.clone();
        layout.update(panel);
        layout.validate()?;
        write_preferences(&self.path, &values, &layout)?;
        self.panel_layout = layout;
        self.modified = values;
        Ok(())
    }

    pub fn toggle(&mut self, name: &str) -> Result<(), String> {
        let next = match self.get(name) {
            PrefValue::Bool(value) => PrefValue::Bool(!value),
            _ => return Err(format!("preference {name} is not boolean")),
        };
        self.set(name, next)
    }

    pub fn rows(&self, filter: &str) -> Vec<PrefRow> {
        let filter = filter.to_lowercase();
        let mut rows: Vec<_> = entries()
            .filter(|pref| cfg!(feature = "panels") || flat_list_preference(pref.name))
            .filter(|pref| pref.name.to_lowercase().contains(&filter))
            .map(|pref| PrefRow {
                name: pref.name,
                kind: pref.kind,
                kind_label: kind_label(pref.kind),
                value_text: value_text(self.get(pref.name)),
                modified: self.is_modified(pref.name),
                description: pref.description,
            })
            .collect();
        rows.sort_by(|left, right| left.name.cmp(right.name));
        rows
    }

    pub fn command_for_chord(&self, chord: &str) -> Option<&'static str> {
        shortcuts::command_for_chord(&self.modified, chord)
    }

    fn default_value(&self, name: &str) -> &PrefValue {
        self.defaults
            .get(name)
            .expect("every registered preference has a default")
    }
}

fn flat_list_preference(name: &str) -> bool {
    !name.to_ascii_lowercase().contains("panel")
        && !name.starts_with("sidebar.nav_")
        && !matches!(
            name,
            "tabs.tree"
                | "tabs.tree_limit"
                | "tabs.follow_automatic_move"
                | "tabs.level_dots"
                | "omnibox.move_to_group"
                | "omnibox.move_to_group_prefix"
        )
}

fn entries() -> impl Iterator<Item = &'static PrefEntry> {
    let entries = PREFS
        .iter()
        .chain(mouse::ENTRIES)
        .chain(shortcuts::ENTRIES)
        .chain(appearance::ENTRIES)
        .chain(tab_prefs::TAB_PREFS);
    #[cfg(feature = "bookmarks")]
    let entries = entries.chain(bookmarks::ENTRIES);
    entries.chain(menu::ENTRIES)
}

fn find_pref(name: &str) -> Option<&'static PrefEntry> {
    entries().find(|pref| pref.name == name)
}

fn default_values() -> BTreeMap<String, PrefValue> {
    entries()
        .map(|pref| (pref.name.to_owned(), pref.default.to_value()))
        .collect()
}

type ParsedPreferences = (BTreeMap<String, PrefValue>, PanelLayout);

fn parse_preferences(contents: &str, path: &Path) -> Result<ParsedPreferences, String> {
    let mut table: toml::Table = contents
        .parse()
        .map_err(|error| format!("parse {}: {error}", path.display()))?;
    let raw_layout = table.remove(PANEL_LAYOUT);
    #[cfg(not(feature = "panels"))]
    let layout = {
        drop(raw_layout);
        PanelLayout::default()
    };
    #[cfg(feature = "panels")]
    let layout = parse_panel_layout(raw_layout)
        .map_err(|error| format!("parse {} {PANEL_LAYOUT}: {error}", path.display()))?;
    let mut flattened = BTreeMap::new();
    flatten_table(&table, "", &mut flattened);
    let mut values = flattened
        .into_iter()
        .filter_map(|(name, raw)| load_value(&name, &raw))
        .collect();
    shortcuts::remove_binding_conflicts(&mut values);
    Ok((values, layout))
}

#[cfg(feature = "panels")]
fn parse_panel_layout(raw: Option<toml::Value>) -> Result<PanelLayout, String> {
    let Some(raw) = raw else {
        return Ok(PanelLayout::default());
    };
    let mut layout: PanelLayout = raw
        .try_into()
        .map_err(|error: toml::de::Error| error.to_string())?;
    layout.ensure_agent_panel();
    layout.validate()?;
    Ok(layout)
}

fn flatten_table(table: &toml::Table, prefix: &str, flattened: &mut BTreeMap<String, toml::Value>) {
    for (key, value) in table {
        let name = if prefix.is_empty() {
            key.clone()
        } else {
            format!("{prefix}.{key}")
        };
        if let Some(nested) = value.as_table() {
            flatten_table(nested, &name, flattened);
        } else {
            flattened.insert(name, value.clone());
        }
    }
}

fn load_value(name: &str, raw: &toml::Value) -> Option<(String, PrefValue)> {
    let Some(pref) = find_pref(name) else {
        log::warn!("ignoring unknown preference key {name:?}");
        return None;
    };
    let value = match raw {
        toml::Value::Boolean(value) => PrefValue::Bool(*value),
        toml::Value::Integer(value) => PrefValue::Int(*value),
        toml::Value::String(value) => PrefValue::Str(value.clone()),
        _ => {
            log::warn!("invalid value type for preference {name:?}; using default");
            return None;
        }
    };
    let value = match normalize_value(pref, value) {
        Ok(value) => value,
        Err(error) => {
            log::warn!("invalid preference {name:?}: {error}; using default");
            return None;
        }
    };
    if value == pref.default.to_value() {
        return None;
    }
    Some((name.to_owned(), value))
}

fn normalize_value(pref: &PrefEntry, value: PrefValue) -> Result<PrefValue, String> {
    if let (PrefKind::Shortcut, PrefValue::Str(text)) = (pref.kind, &value) {
        return shortcuts::normalize_chord(text).map(PrefValue::Str);
    }
    validate_value(pref, &value)?;
    Ok(value)
}

fn validate_value(pref: &PrefEntry, value: &PrefValue) -> Result<(), String> {
    match (pref.kind, value) {
        #[cfg(feature = "panels")]
        (PrefKind::String, PrefValue::Str(value)) if pref.name == NAV_LAYOUT => {
            nav_items(value).map(|_| ())
        }
        (PrefKind::String, PrefValue::Str(value))
            if menu::menu_layout_kind(pref.name).is_some() =>
        {
            menu::read_layout(pref.name, value).map(|_| ())
        }
        #[cfg(feature = "containers")]
        (PrefKind::String, PrefValue::Str(value)) if pref.name == menu::IGNORE_CONTAINERS => {
            menu::parse_container_rules(value)
                .map(|_| ())
                .map_err(|error| error.to_string())
        }
        (PrefKind::Bool, PrefValue::Bool(_)) | (PrefKind::String, PrefValue::Str(_)) => Ok(()),
        (PrefKind::Int { min, max }, PrefValue::Int(value)) if (min..=max).contains(value) => {
            Ok(())
        }
        (PrefKind::Int { min, max }, PrefValue::Int(value)) => {
            Err(format!("value {value} is outside {min}..={max}"))
        }
        (PrefKind::Choice(choices), PrefValue::Str(value)) if choices.contains(&value.as_str()) => {
            Ok(())
        }
        (PrefKind::Choice(choices), PrefValue::Str(value)) => Err(format!(
            "value {value:?} is not one of {}",
            choices.join(", ")
        )),
        _ => Err(format!("wrong value type for {}", pref.name)),
    }
}

fn kind_label(kind: PrefKind) -> &'static str {
    match kind {
        PrefKind::Bool => "boolean",
        PrefKind::Int { .. } => "integer",
        PrefKind::Choice(_) | PrefKind::String => "string",
        PrefKind::Shortcut => "shortcut",
    }
}

fn value_text(value: &PrefValue) -> String {
    match value {
        PrefValue::Bool(value) => value.to_string(),
        PrefValue::Int(value) => value.to_string(),
        PrefValue::Str(value) => value.clone(),
    }
}

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

fn write_preferences(
    path: &Path,
    values: &BTreeMap<String, PrefValue>,
    layout: &PanelLayout,
) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|error| format!("create {}: {error}", parent.display()))?;
    let contents = serialize_preferences(values, layout)?;
    let temp_path = temporary_path(path);
    write_and_replace(path, &temp_path, contents.as_bytes())
}

fn serialize_preferences(
    values: &BTreeMap<String, PrefValue>,
    layout: &PanelLayout,
) -> Result<String, String> {
    let mut table = toml::Table::new();
    for (name, value) in values {
        let raw = match value {
            PrefValue::Bool(value) => toml::Value::Boolean(*value),
            PrefValue::Int(value) => toml::Value::Integer(*value),
            PrefValue::Str(value) => toml::Value::String(value.clone()),
        };
        table.insert(name.clone(), raw);
    }
    if cfg!(feature = "panels") && layout != &PanelLayout::default() {
        let layout = toml::Value::try_from(layout)
            .map_err(|error| format!("serialize {PANEL_LAYOUT}: {error}"))?;
        table.insert(PANEL_LAYOUT.into(), layout);
    }
    toml::to_string_pretty(&toml::Value::Table(table))
        .map_err(|error| format!("serialize preferences: {error}"))
}

fn temporary_path(path: &Path) -> PathBuf {
    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let file_name = path.file_name().unwrap_or_default().to_string_lossy();
    path.with_file_name(format!(
        ".{file_name}.{}.{}.tmp",
        std::process::id(),
        sequence
    ))
}

fn write_and_replace(path: &Path, temp_path: &Path, contents: &[u8]) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(temp_path)
        .map_err(|error| format!("create {}: {error}", temp_path.display()))?;
    let write_result = file.write_all(contents).and_then(|()| file.sync_all());
    drop(file);
    let result = write_result
        .map_err(|error| format!("write {}: {error}", temp_path.display()))
        .and_then(|()| {
            fs::rename(temp_path, path)
                .map_err(|error| format!("replace {}: {error}", path.display()))
        });
    if result.is_err() {
        remove_temp_file(temp_path);
    }
    result
}

fn remove_temp_file(path: &Path) {
    if let Err(error) = fs::remove_file(path) {
        log::error!(
            "remove temporary preference file {}: {error}",
            path.display()
        );
    }
}

#[cfg(test)]
mod invariant_fuzz;

#[cfg(test)]
mod tests {
    use super::*;

    /// A unique directory per test; parallel tests never share or remove each other's files.
    struct TempDir(tempfile::TempDir);

    impl TempDir {
        fn new() -> Self {
            Self(tempfile::tempdir().expect("create test directory"))
        }

        fn prefs_path(&self) -> PathBuf {
            self.0.path().join("browser/prefs.toml")
        }
    }

    #[cfg(all(feature = "panels", feature = "containers"))]
    #[test]
    fn panel_edit_survives_scalar_preference_writes_and_reload() {
        use crate::panel_layout::{Panel, PanelIcon};
        let root = TempDir::new();
        let path = root.prefs_path();
        let mut prefs = Prefs::load(&path).unwrap();
        prefs
            .set(PANEL_CONTAINER_PREFS[1], PrefValue::Str("legacy".into()))
            .unwrap();
        let mut layout = prefs.panel_layout().clone();
        assert_eq!(
            layout
                .panels()
                .iter()
                .map(|panel| panel.name.as_str())
                .collect::<Vec<_>>(),
            ["Tabs", "Reddit", "Youtube", "Globalcomix", "Agent"]
        );
        let id = layout.insert(Panel {
            name: "Research".into(),
            icon: PanelIcon::Flask,
            no_empty: true,
            ..Panel::default()
        });
        layout.reorder(id, 1);
        layout.remove(2);
        prefs.save_panel_layout(layout.clone()).unwrap();
        prefs
            .set("sidebar.nav_counts", PrefValue::Bool(false))
            .unwrap();
        let loaded = Prefs::load(path).unwrap();
        assert_eq!(loaded.panel_layout(), &layout);
        assert_eq!(loaded.str(PANEL_CONTAINER_PREFS[1]), "legacy");
        let mut loaded = loaded;
        let mut reddit = loaded.panel_layout().find(1).unwrap().clone();
        reddit.default_container = Some("work".into());
        loaded.save_panel_definition(reddit).unwrap();
        let reopened = Prefs::load(root.prefs_path()).unwrap();
        assert_eq!(reopened.str(PANEL_CONTAINER_PREFS[1]), "work");
        assert!(
            reopened
                .panel_layout()
                .find(1)
                .unwrap()
                .default_container
                .is_none()
        );
        assert!(!loaded.bool("sidebar.nav_counts"));
    }

    #[cfg(all(feature = "panels", feature = "containers"))]
    #[test]
    fn clearing_builtin_panel_container_persists_only_that_override() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("prefs.toml");
        let mut prefs = Prefs::load(&path).unwrap();
        let reddit_key = PANEL_CONTAINER_PREFS[1];
        let youtube_key = PANEL_CONTAINER_PREFS[2];
        prefs
            .set(reddit_key, PrefValue::Str("work".into()))
            .unwrap();
        prefs
            .set(youtube_key, PrefValue::Str("personal".into()))
            .unwrap();
        let mut reddit = prefs.panel_layout().find(1).unwrap().clone();
        reddit.default_container = None;
        prefs.save_panel_definition(reddit).unwrap();

        for store in [&prefs, &Prefs::load(&path).unwrap()] {
            assert_eq!(store.str(reddit_key), "");
            assert!(!store.is_modified(reddit_key));
            assert_eq!(store.str(youtube_key), "personal");
        }
    }

    #[cfg(feature = "panels")]
    #[test]
    fn saving_deleted_panel_is_rejected_without_changing_preferences() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("prefs.toml");
        let mut prefs = Prefs::load(&path).unwrap();
        let mut layout = prefs.panel_layout().clone();
        let mut stale = layout.find(1).unwrap().clone();
        layout.remove(stale.id);
        prefs.save_panel_layout(layout.clone()).unwrap();
        let original = fs::read(&path).unwrap();
        stale.name = "Stale edit".into();

        let error = prefs.save_panel_definition(stale).unwrap_err();
        assert_eq!(error, "This panel no longer exists.");
        assert_eq!(prefs.panel_layout(), &layout);
        assert_eq!(fs::read(&path).unwrap(), original);
    }

    #[cfg(feature = "panels")]
    #[test]
    fn routing_ties_follow_loaded_and_live_nav_layout() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("prefs.toml");
        fs::write(
            &path,
            r#"
            "sidebar.nav_layout" = "panel-0 panel-2 panels"
            [panel_layout]
            next_id = 3
            nav_order = [0, 2, 1]
            [[panel_layout.panels]]
            id = 0
            [[panel_layout.panels]]
            id = 1
            move_rules = [{ url = "docs.example" }]
            [[panel_layout.panels]]
            id = 2
            move_rules = [{ url = "docs.example" }]
        "#,
        )
        .unwrap();
        let destination =
            |prefs: &Prefs| prefs.route_tab(0, "https://docs.example/atlas", None, true);
        let mut prefs = Prefs::load(&path).unwrap();
        assert_eq!(destination(&prefs), Some(2));
        prefs
            .set(NAV_LAYOUT, PrefValue::Str("panel-0 panels panel-2".into()))
            .unwrap();
        assert_eq!(destination(&prefs), Some(1));
        assert_eq!(destination(&Prefs::load(&path).unwrap()), Some(1));
        prefs.reset(NAV_LAYOUT).unwrap();
        assert_eq!(destination(&prefs), Some(2));
    }

    #[cfg(feature = "panels")]
    #[test]
    fn invalid_navigation_layouts_leave_live_and_saved_preferences_unchanged() {
        let dir = TempDir::new();
        let path = dir.prefs_path();
        let mut prefs = Prefs::load(&path).unwrap();
        let layout = "panels sd-1 search sp-0 settings";
        prefs
            .set(NAV_LAYOUT, PrefValue::Str(layout.into()))
            .unwrap();

        for (invalid, message) in [
            ("panels unknown", "Unknown navigation item \"unknown\""),
            ("panels sp-0 sp-0", "Duplicate navigation item \"sp-0\""),
            ("search settings", "Navigation layout needs a 'panels' item"),
        ] {
            let error = prefs
                .set(NAV_LAYOUT, PrefValue::Str(invalid.into()))
                .unwrap_err();
            assert_eq!(error, message);
            assert_eq!(prefs.str(NAV_LAYOUT), layout);
            assert_eq!(Prefs::load(&path).unwrap().str(NAV_LAYOUT), layout);
        }
    }

    #[test]
    fn defaults_are_available_without_a_file() {
        let temp = TempDir::new();
        let prefs = Prefs::load(temp.prefs_path()).unwrap();
        assert_eq!(prefs.str("search.default_engine"), "b");
        assert_eq!(prefs.int("search.input_timeout"), 300);
        assert!(prefs.bool("session.restore"));
        assert!(!prefs.is_modified("session.restore"));
    }

    #[test]
    fn preferences_paths_respect_process_environment() {
        // Each scenario runs in a child so parallel tests keep their environment and cwd.
        const EXPECTED_PATH: &str = "BROWSER_PREFS_TEST_EXPECTED_PATH";
        if let Some(expected) = env::var_os(EXPECTED_PATH) {
            assert_eq!(Prefs::default_path(), PathBuf::from(expected));
            let mut prefs = Prefs::load("relative.toml").unwrap();
            prefs
                .set("session.restore", PrefValue::Bool(false))
                .unwrap();
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let cases = [
            (Some("config"), Some("home"), "config"),
            (None, Some("home"), "home/.config"),
            (Some(""), Some("home"), "home/.config"),
            (None, None, "./.config"),
        ];
        for (config, home, root) in cases {
            let expected = format!("{root}/{}/prefs.toml", crate::APP_ID);
            let executable = env::current_exe().unwrap();
            let mut command = std::process::Command::new(executable);
            command
                .args([
                    "--exact",
                    "prefs::tests::preferences_paths_respect_process_environment",
                ])
                .current_dir(directory.path())
                .env(EXPECTED_PATH, expected);
            for (name, value) in [("XDG_CONFIG_HOME", config), ("HOME", home)] {
                match value {
                    Some(value) => command.env(name, value),
                    None => command.env_remove(name),
                };
            }
            let output = command.output().unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stdout)
            );
            let written = directory.path().join("relative.toml");
            assert!(!Prefs::load(&written).unwrap().bool("session.restore"));
            fs::remove_file(written).unwrap();
        }
    }

    #[test]
    fn unreadable_preferences_report_the_path() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("prefs.toml");
        fs::create_dir(&path).unwrap();
        let error = Prefs::load(&path).unwrap_err();
        assert!(error.starts_with(&format!("read {}:", path.display())));
        assert!(path.is_dir());
    }

    #[test]
    fn malformed_preferences_are_rejected_without_rewriting_the_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("prefs.toml");
        for (contents, context) in [
            ("[history", format!("parse {}:", path.display())),
            ("session.restore =", format!("parse {}:", path.display())),
            #[cfg(feature = "panels")]
            (
                "panel_layout = true",
                format!("parse {} panel_layout:", path.display()),
            ),
            #[cfg(feature = "panels")]
            (
                "[panel_layout]\nnext_id = 1\npanels = []",
                format!("parse {} panel_layout:", path.display()),
            ),
        ] {
            fs::write(&path, contents).unwrap();
            let error = Prefs::load(&path).unwrap_err();
            assert!(error.starts_with(&context), "{error}");
            assert_eq!(fs::read_to_string(&path).unwrap(), contents);
        }
    }

    #[test]
    #[should_panic(expected = "unregistered preference: history.missing")]
    fn getting_unknown_preference_panics() {
        let directory = tempfile::tempdir().unwrap();
        let prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
        prefs.get("history.missing");
    }

    #[cfg(not(feature = "history"))]
    #[test]
    #[should_panic(expected = "unregistered preference: history.enabled")]
    fn removed_history_preference_stays_unregistered() {
        let directory = tempfile::tempdir().unwrap();
        let prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
        prefs.bool("history.enabled");
    }

    #[test]
    #[should_panic(expected = "unregistered preference: history.missing")]
    fn checking_unknown_preference_modification_panics() {
        let directory = tempfile::tempdir().unwrap();
        let prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
        prefs.is_modified("history.missing");
    }

    #[test]
    fn integer_range_includes_both_bounds() {
        let directory = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
        for value in [0, 20] {
            prefs
                .set("search.input_timeout", PrefValue::Int(value))
                .unwrap();
            assert_eq!(prefs.int("search.input_timeout"), value);
        }
        assert_eq!(
            prefs.set("search.input_timeout", PrefValue::Int(1501)),
            Err("value 1501 is outside 0..=1500".into())
        );
    }

    #[test]
    #[should_panic(expected = "preference search.input_timeout is not boolean")]
    fn reading_integer_as_boolean_panics() {
        let directory = tempfile::tempdir().unwrap();
        let prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
        prefs.bool("search.input_timeout");
    }

    #[test]
    #[should_panic(expected = "preference session.restore is not an integer")]
    fn reading_boolean_as_integer_panics() {
        let directory = tempfile::tempdir().unwrap();
        let prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
        prefs.int("session.restore");
    }

    #[test]
    #[should_panic(expected = "preference session.restore is not a string")]
    fn reading_boolean_as_string_panics() {
        let directory = tempfile::tempdir().unwrap();
        let prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
        prefs.str("session.restore");
    }

    #[test]
    #[cfg(feature = "panels")]
    fn shortcut_edits_validate_persist_and_reset() {
        let temp = TempDir::new();
        let path = temp.prefs_path();
        let mut prefs = Prefs::load(&path).unwrap();
        let next = "shortcuts.next_panel";
        let fold = "shortcuts.fold_branch";
        assert_eq!(prefs.command_for_chord("alt-."), Some("next_panel"));
        assert!(
            prefs
                .set(fold, PrefValue::Str("Alt+Period".into()))
                .is_err()
        );
        assert!(prefs.set(fold, PrefValue::Str("alt-frog".into())).is_err());
        assert!(prefs.set(fold, PrefValue::Str("Shift+Z".into())).is_err());
        assert!(prefs.set(fold, PrefValue::Str("Ctrl+3".into())).is_err());
        assert!(!path.exists());
        prefs.set(next, PrefValue::Str("".into())).unwrap();
        prefs
            .set(fold, PrefValue::Str("Alt+Period".into()))
            .unwrap();
        let mut prefs = Prefs::load(&path).unwrap();
        assert_eq!(prefs.command_for_chord("alt-."), Some("fold_branch"));
        assert!(prefs.reset(next).is_err());
        prefs.reset(fold).unwrap();
        prefs.reset(next).unwrap();
        let prefs = Prefs::load(&path).unwrap();
        assert_eq!(prefs.command_for_chord("alt-."), Some("next_panel"));
        assert!(!prefs.is_modified(next));
    }

    #[test]
    #[cfg(feature = "panels")]
    fn loading_conflicting_shortcuts_preserves_valid_bindings_and_defaults() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("prefs.toml");
        let original = r#""shortcuts.fold_branch" = "Alt+K"
"shortcuts.expand_branch" = "Alt+K"
"shortcuts.toggle_branch" = "Alt+Period"
"shortcuts.copy_url" = "Alt+J"
"#;
        fs::write(&path, original).unwrap();
        let mut prefs = Prefs::load(&path).unwrap();
        assert_eq!(prefs.command_for_chord("alt-k"), Some("fold_branch"));
        assert_eq!(prefs.str("shortcuts.expand_branch"), "");
        assert_eq!(prefs.str("shortcuts.toggle_branch"), "");
        assert_eq!(prefs.command_for_chord("alt-."), Some("next_panel"));
        assert_eq!(prefs.command_for_chord("alt-j"), Some("copy_url"));
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        prefs
            .set("shortcuts.expand_branch", PrefValue::Str("Alt+M".into()))
            .unwrap();
        let reopened = Prefs::load(&path).unwrap();
        assert_eq!(reopened.command_for_chord("alt-k"), Some("fold_branch"));
        assert_eq!(reopened.command_for_chord("alt-m"), Some("expand_branch"));
        assert_eq!(reopened.command_for_chord("alt-."), Some("next_panel"));
        assert_eq!(reopened.command_for_chord("alt-j"), Some("copy_url"));
    }

    #[test]
    fn custom_sidebar_bindings_can_override_window_and_quit_shortcuts() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("prefs.toml");
        let mut prefs = Prefs::load(&path).unwrap();
        let bindings = [
            ("fold_branch", "Ctrl+N", "ctrl-n"),
            ("expand_branch", "Ctrl+Shift+P", "ctrl-shift-p"),
            ("toggle_branch", "Ctrl+Shift+Q", "ctrl-shift-q"),
        ];
        for (command, entered, _) in bindings {
            prefs
                .set(
                    &format!("shortcuts.{command}"),
                    PrefValue::Str(entered.into()),
                )
                .unwrap();
        }
        let reopened = Prefs::load(path).unwrap();
        for (command, _, chord) in bindings {
            assert_eq!(prefs.command_for_chord(chord), Some(command));
            assert_eq!(reopened.command_for_chord(chord), Some(command));
        }
    }

    #[cfg(all(feature = "panels", feature = "containers"))]
    #[test]
    fn panel_defaults_are_independent_and_optional() {
        let temp = TempDir::new();
        let path = temp.prefs_path();
        let mut prefs = Prefs::load(&path).unwrap();
        assert!(
            PANEL_CONTAINER_PREFS
                .iter()
                .all(|name| prefs.str(name).is_empty())
        );

        let reddit = "panels.reddit.default_container";
        prefs
            .set(reddit, PrefValue::Str("personal".into()))
            .unwrap();
        let reloaded = Prefs::load(&path).unwrap();
        assert_eq!(reloaded.str(reddit), "personal");
        assert!(reloaded.str("panels.tabs.default_container").is_empty());

        prefs.reset(reddit).unwrap();
        assert!(Prefs::load(&path).unwrap().str(reddit).is_empty());
    }

    #[test]
    fn set_persists_only_modified_values_and_reload_restores_them() {
        let temp = TempDir::new();
        let path = temp.prefs_path();
        let mut prefs = Prefs::load(&path).unwrap();
        prefs
            .set("session.restore", PrefValue::Bool(false))
            .unwrap();
        prefs
            .set("search.input_timeout", PrefValue::Int(12))
            .unwrap();
        let contents = fs::read_to_string(&path).unwrap();
        assert!(contents.contains("\"session.restore\" = false"));
        assert!(contents.contains("\"search.input_timeout\" = 12"));
        assert!(!contents.contains("search.default_engine"));
        let reloaded = Prefs::load(&path).unwrap();
        assert!(!reloaded.bool("session.restore"));
        assert_eq!(reloaded.int("search.input_timeout"), 12);
    }

    #[test]
    fn nested_preferences_are_validated_and_saved_as_flat_overrides() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("prefs.toml");
        fs::write(
            &path,
            r#"
[history]
enabled = false
suggestions = 21
left_click_activate = false
[search]
default_engine = "g"
"#,
        )
        .unwrap();

        let mut prefs = Prefs::load(&path).unwrap();
        #[cfg(feature = "history")]
        assert!(!prefs.bool("history.enabled"));
        assert_eq!(prefs.int("search.input_timeout"), 300);
        assert!(!prefs.is_modified("search.input_timeout"));
        #[cfg(feature = "history")]
        assert!(!prefs.is_modified("history.left_click_activate"));
        assert_eq!(prefs.str("search.default_engine"), "g");

        prefs
            .set("search.input_timeout", PrefValue::Int(12))
            .unwrap();
        let saved: toml::Table = fs::read_to_string(&path).unwrap().parse().unwrap();
        #[cfg(feature = "history")]
        let expected: toml::Table = r#"
"history.enabled" = false
"search.default_engine" = "g"
"search.input_timeout" = 12
"#
        .parse()
        .unwrap();
        #[cfg(not(feature = "history"))]
        let expected: toml::Table = r#"
"search.default_engine" = "g"
"search.input_timeout" = 12
"#
        .parse()
        .unwrap();
        assert_eq!(saved, expected);

        let reloaded = Prefs::load(&path).unwrap();
        #[cfg(feature = "history")]
        assert!(!reloaded.bool("history.enabled"));
        #[cfg(not(feature = "history"))]
        assert!(reloaded.bool("session.restore"));
        assert_eq!(reloaded.int("search.input_timeout"), 12);
        assert_eq!(reloaded.str("search.default_engine"), "g");
    }

    #[cfg(all(feature = "panels", feature = "bookmarks", feature = "containers"))]
    #[test]
    fn container_cleanup_persists_legacy_and_converted_panel_settings_together() {
        use crate::panel_layout::{AuxiliaryPanel, AuxiliaryPanelKind, Panel};
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("prefs.toml");
        let mut prefs = Prefs::load(&path).unwrap();
        prefs
            .set(PANEL_CONTAINER_PREFS[1], PrefValue::Str("work".into()))
            .unwrap();
        prefs
            .set(PANEL_CONTAINER_PREFS[2], PrefValue::Str("other".into()))
            .unwrap();
        let mut layout = prefs.panel_layout().clone();
        let panel = Panel {
            default_container: Some("work".into()),
            drop_container: Some("other".into()),
            ..Panel::default()
        };
        let live = layout.insert(panel.clone());
        let converted = layout.insert(panel);
        layout
            .replace_tabs_with_bookmarks(
                converted,
                AuxiliaryPanel::new(AuxiliaryPanelKind::Bookmarks),
            )
            .unwrap();
        prefs.save_panel_layout(layout.clone()).unwrap();
        let original = fs::read(&path).unwrap();
        let previous = directory.path().join("previous.toml");
        fs::rename(&path, &previous).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(prefs.clear_panel_container("work").is_err());
        assert_eq!(prefs.panel_layout(), &layout);
        assert_eq!(prefs.str(PANEL_CONTAINER_PREFS[1]), "work");
        assert_eq!(fs::read(&previous).unwrap(), original);

        fs::remove_dir(&path).unwrap();
        fs::rename(previous, &path).unwrap();
        prefs.clear_panel_container("work").unwrap();
        let reopened = Prefs::load(&path).unwrap();
        for store in [&prefs, &reopened] {
            assert_eq!(store.str(PANEL_CONTAINER_PREFS[1]), "");
            assert_eq!(store.str(PANEL_CONTAINER_PREFS[2]), "other");
            let layout = store.panel_layout();
            let saved = layout
                .find_auxiliary(converted)
                .unwrap()
                .source_tabs
                .as_ref()
                .unwrap();
            for panel in [layout.find(live).unwrap(), saved] {
                assert_eq!(panel.default_container, None);
                assert_eq!(panel.drop_container.as_deref(), Some("other"));
            }
        }
    }

    #[cfg(feature = "panels")]
    #[test]
    fn saving_default_nav_order_removes_the_override_immediately() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("prefs.toml");
        let mut prefs = Prefs::load(&path).unwrap();
        prefs.save_nav_order(DEFAULT_NAV_LAYOUT.into()).unwrap();
        assert!(!prefs.is_modified(NAV_LAYOUT));
        assert!(!fs::read_to_string(&path).unwrap().contains(NAV_LAYOUT));

        prefs
            .save_nav_order("panel-1 panels settings".into())
            .unwrap();
        assert!(prefs.is_modified(NAV_LAYOUT));
        prefs.save_nav_order(DEFAULT_NAV_LAYOUT.into()).unwrap();
        for store in [&prefs, &Prefs::load(&path).unwrap()] {
            assert_eq!(store.str(NAV_LAYOUT), DEFAULT_NAV_LAYOUT);
            assert!(!store.is_modified(NAV_LAYOUT));
        }
        let saved: toml::Table = fs::read_to_string(&path).unwrap().parse().unwrap();
        assert!(!saved.contains_key(NAV_LAYOUT));
        assert!(saved.contains_key(PANEL_LAYOUT));
    }

    #[cfg(feature = "panels")]
    #[test]
    fn failing_to_save_nav_order_preserves_the_layout_and_tokens() {
        let temp = TempDir::new();
        let path = temp.prefs_path();
        let mut prefs = Prefs::load(&path).unwrap();
        let original = "panel-0 panel-1 panels settings";
        let changed = "panel-1 panel-0 panels settings";
        prefs.save_nav_order(original.into()).unwrap();
        let order = |prefs: &Prefs| {
            prefs
                .panel_layout()
                .panels()
                .iter()
                .map(|panel| panel.id)
                .collect::<Vec<_>>()
        };
        let previous_file = path.with_extension("previous");
        fs::rename(&path, &previous_file).unwrap();
        fs::create_dir(&path).unwrap();

        assert!(prefs.save_nav_order(changed.into()).is_err());
        assert_eq!(prefs.str(NAV_LAYOUT), original);
        assert_eq!(order(&prefs), [0, 1, 2, 3, 4]);

        fs::remove_dir(&path).unwrap();
        fs::rename(previous_file, &path).unwrap();
        prefs.save_nav_order(changed.into()).unwrap();
        let reloaded = Prefs::load(&path).unwrap();
        assert_eq!(reloaded.str(NAV_LAYOUT), changed);
        assert_eq!(order(&reloaded), [1, 0, 2, 3, 4]);
    }

    #[cfg(feature = "panels")]
    #[test]
    fn unrepresentable_panel_layout_preserves_live_and_saved_preferences() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("prefs.toml");
        let mut prefs = Prefs::load(&path).unwrap();
        prefs
            .set("session.restore", PrefValue::Bool(false))
            .unwrap();
        let original = fs::read(&path).unwrap();
        let layout = prefs.panel_layout().clone();
        let mut raw = serde_json::to_value(&layout).unwrap();
        raw["next_id"] = serde_json::json!(i64::MAX as u64 + 1);
        let unrepresentable: PanelLayout = serde_json::from_value(raw).unwrap();

        let error = prefs.save_panel_layout(unrepresentable).unwrap_err();
        assert!(error.starts_with("serialize panel_layout:"), "{error}");
        assert_eq!(prefs.panel_layout(), &layout);
        assert_eq!(fs::read(&path).unwrap(), original);
    }

    #[test]
    fn failed_temp_creation_preserves_existing_file() {
        let temp = TempDir::new();
        let path = temp.0.path().join("prefs.toml");
        let temp_path = temp.0.path().join("prefs.tmp");
        fs::write(&path, "original preferences").unwrap();
        fs::write(&temp_path, "another writer's data").unwrap();

        let error = write_and_replace(&path, &temp_path, b"new preferences").unwrap_err();

        assert!(error.starts_with(&format!("create {}:", temp_path.display())));
        assert_eq!(
            fs::read_to_string(temp_path).unwrap(),
            "another writer's data"
        );
        assert_eq!(fs::read_to_string(path).unwrap(), "original preferences");
    }

    #[test]
    fn failed_replace_removes_created_temp_file() {
        let temp = TempDir::new();
        let path = temp.0.path().join("prefs.toml");
        let temp_path = temp.0.path().join("prefs.tmp");
        fs::create_dir(&path).unwrap();

        let error = write_and_replace(&path, &temp_path, b"new preferences").unwrap_err();

        assert!(error.starts_with(&format!("replace {}:", path.display())));
        assert!(!temp_path.exists());
        assert!(path.is_dir());
    }

    #[test]
    fn reset_removes_preference_from_file() {
        let temp = TempDir::new();
        let path = temp.prefs_path();
        let mut prefs = Prefs::load(&path).unwrap();
        prefs
            .set("session.restore", PrefValue::Bool(false))
            .unwrap();
        prefs.reset("session.restore").unwrap();
        assert!(
            !fs::read_to_string(path)
                .unwrap()
                .contains("session.restore")
        );
        assert!(prefs.bool("session.restore"));
        assert!(!prefs.is_modified("session.restore"));
    }

    #[test]
    fn rejects_invalid_choice_and_integer_range() {
        let temp = TempDir::new();
        let mut prefs = Prefs::load(temp.prefs_path()).unwrap();
        assert!(
            prefs
                .set("search.default_engine", PrefValue::Str("unknown".into()))
                .is_err()
        );
        assert!(
            prefs
                .set("search.input_timeout", PrefValue::Int(1501))
                .is_err()
        );
        assert_eq!(prefs.str("search.default_engine"), "b");
        assert_eq!(prefs.int("search.input_timeout"), 300);
    }

    #[test]
    fn ignores_unknown_keys_and_wrongly_typed_values() {
        let temp = TempDir::new();
        let path = temp.prefs_path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            r#""session.restore" = 17
"unknown.option" = true
"search.input_timeout" = [12]
"search.default_engine" = 1.5
"tabs.preview" = true
"#,
        )
        .unwrap();
        let prefs = Prefs::load(path).unwrap();
        assert!(prefs.bool("session.restore"));
        assert!(!prefs.is_modified("session.restore"));
        assert_eq!(prefs.int("search.input_timeout"), 300);
        assert!(!prefs.is_modified("search.input_timeout"));
        assert_eq!(prefs.str("search.default_engine"), "b");
        assert!(!prefs.is_modified("search.default_engine"));
        assert!(prefs.bool("tabs.preview"));
    }

    #[test]
    fn range_and_choice_errors_name_the_allowed_values() {
        let temp = TempDir::new();
        let mut prefs = Prefs::load(temp.prefs_path()).unwrap();
        let area = "mouse.scrollThroughTabsScrollArea";
        prefs.set(area, PrefValue::Int(-1000)).unwrap();
        assert_eq!(
            prefs.set(area, PrefValue::Int(-1001)),
            Err("value -1001 is outside -1000..=1000".into())
        );
        assert_eq!(
            prefs.set("tabs.move_new_tab_pin", PrefValue::Str("middle".into())),
            Err("value \"middle\" is not one of start, end".into())
        );
    }

    #[cfg(not(feature = "panels"))]
    #[test]
    fn flat_sidebar_cannot_enable_trees_or_offer_panel_settings() {
        let temp = TempDir::new();
        let mut prefs = Prefs::load(temp.prefs_path()).unwrap();
        prefs.set("tabs.tree", PrefValue::Bool(true)).unwrap();
        assert!(!prefs.bool("tabs.tree"));
        for name in ["tabs.tree", "sidebar.nav_", "panel"] {
            assert!(prefs.rows(name).is_empty(), "{name}");
        }
        assert_eq!(prefs.rows("session.restore").len(), 1);
        for key in [
            "sidebar.nav_layout",
            "omnibox.move_to_panel",
            "shortcuts.new_tab_on_panel",
        ] {
            assert!(
                prefs
                    .set(key, PrefValue::Bool(true))
                    .unwrap_err()
                    .starts_with("unregistered preference:")
            );
        }
        assert_eq!(prefs.command_for_chord("ctrl-space"), None);
    }

    #[test]
    fn rows_filter_case_insensitively_and_report_modified_values() {
        let temp = TempDir::new();
        let mut prefs = Prefs::load(temp.prefs_path()).unwrap();
        #[cfg(feature = "history")]
        prefs
            .set("history.enabled", PrefValue::Bool(false))
            .unwrap();
        #[cfg(not(feature = "history"))]
        prefs
            .set("session.restore", PrefValue::Bool(false))
            .unwrap();
        #[cfg(feature = "history")]
        {
            let rows = prefs.rows("HISTORY.");
            assert!(rows.iter().all(|row| row.name.starts_with("history.")));
            let enabled = rows
                .iter()
                .find(|row| row.name == "history.enabled")
                .unwrap();
            assert_eq!(
                (enabled.kind, enabled.kind_label),
                (PrefKind::Bool, "boolean")
            );
            assert_eq!(enabled.value_text, "false");
            assert!(enabled.modified);
            let suggestions = rows
                .iter()
                .find(|row| row.name == "history.suggestions")
                .unwrap();
            assert_eq!(
                (suggestions.kind, suggestions.kind_label),
                (PrefKind::Int { min: 0, max: 20 }, "integer")
            );
            assert!(!suggestions.modified);
        }
        #[cfg(not(feature = "history"))]
        {
            assert!(prefs.rows("HISTORY.").is_empty());
            let rows = prefs.rows("SESSION.");
            assert!(rows.iter().all(|row| row.name.starts_with("session.")));
            let restore = rows
                .iter()
                .find(|row| row.name == "session.restore")
                .unwrap();
            assert_eq!(
                (restore.kind, restore.kind_label),
                (PrefKind::Bool, "boolean")
            );
            assert_eq!(restore.value_text, "false");
            assert!(restore.modified);
            let search_rows = prefs.rows("SEARCH.");
            let timeout = search_rows
                .iter()
                .find(|row| row.name == "search.input_timeout")
                .unwrap();
            assert_eq!(
                (timeout.kind, timeout.kind_label),
                (PrefKind::Int { min: 0, max: 1500 }, "integer")
            );
            assert!(!timeout.modified);
        }
        let choices = prefs.rows("tabs.move_new_tab_pin");
        assert_eq!(
            (choices[0].kind, choices[0].kind_label),
            (PrefKind::Choice(&["start", "end"]), "string")
        );
    }

    #[test]
    fn toggling_non_boolean_preserves_live_and_saved_preferences() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("prefs.toml");
        let mut prefs = Prefs::load(&path).unwrap();
        prefs
            .set("search.input_timeout", PrefValue::Int(12))
            .unwrap();
        let original = fs::read(&path).unwrap();

        let error = prefs.toggle("search.input_timeout").unwrap_err();
        assert_eq!(error, "preference search.input_timeout is not boolean");
        assert_eq!(prefs.int("search.input_timeout"), 12);
        assert_eq!(fs::read(&path).unwrap(), original);
    }

    #[test]
    fn toggle_changes_boolean_preference() {
        let temp = TempDir::new();
        let mut prefs = Prefs::load(temp.prefs_path()).unwrap();
        prefs.toggle("session.restore").unwrap();
        assert!(!prefs.bool("session.restore"));
        prefs.toggle("session.restore").unwrap();
        assert!(prefs.bool("session.restore"));
        assert!(!prefs.is_modified("session.restore"));
    }
}
