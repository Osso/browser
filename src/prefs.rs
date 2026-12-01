//! Browser preferences stored as flat, quoted dotted TOML keys in `prefs.toml`.
//! Only values that differ from their registry defaults are written.

use std::collections::BTreeMap;
use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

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
const TAB_POSITIONS: &[&str] = &["start", "end"];
const OPENED_FROM_PAGE: &[&str] = &["sibling", "child"];
// Same order as the sidebar panels.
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

const fn panel_container_pref(name: &'static str) -> PrefEntry {
    PrefEntry {
        name,
        kind: PrefKind::String,
        default: PrefValueRef::Str(""),
        description: "Container ID from containers.toml for new tabs in this panel. Empty means no container.",
    }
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

const fn text(name: &'static str, default: &'static str, description: &'static str) -> PrefEntry {
    PrefEntry {
        name,
        kind: PrefKind::String,
        default: PrefValueRef::Str(default),
        description,
    }
}

const fn choice(
    name: &'static str,
    default: &'static str,
    values: &'static [&'static str],
    description: &'static str,
) -> PrefEntry {
    PrefEntry {
        name,
        kind: PrefKind::Choice(values),
        default: PrefValueRef::Str(default),
        description,
    }
}

static PREFS: &[PrefEntry] = &[
    boolean(
        "sidebar.native_scrollbars",
        true,
        "Use a plain scrollbar instead of the sidebar's overlay scrollbar.",
    ),
    boolean(
        "sidebar.native_scrollbars_thin",
        true,
        "Use a thin plain scrollbar.",
    ),
    boolean(
        "sidebar.native_scrollbars_left",
        false,
        "Place the plain scrollbar on the left.",
    ),
    text(
        "sidebar.copy_tree_indent",
        "",
        "Text repeated for each selected ancestor when copying tabs.",
    ),
    text(
        "sidebar.copy_multi_bullet",
        "",
        "Text substituted for %B when copying multiple tabs.",
    ),
    text(
        "sidebar.copy_templates",
        "HTML:%B<a href=\"%U\">%CT</a>\nMarkdown:%B[%CT](%U)",
        "One Name:template per line. Tokens: %B bullet, %U URL, %T title, %CT custom title or title.",
    ),
    integer(
        "sidebar.tooltip_delay",
        100,
        0,
        5000,
        "Delay in milliseconds before updating tab tooltip details.",
    ),
    text(
        "sidebar.font_family",
        "",
        "Sidebar font family. Empty uses the browser UI font.",
    ),
    boolean(
        "sidebar.animations",
        true,
        "Animate sidebar indicators and popups.",
    ),
    choice(
        "sidebar.animation_speed",
        "norm",
        &["fast", "norm", "slow"],
        "Sidebar animation speed.",
    ),
    choice(
        "sidebar.theme",
        "proton",
        &["proton", "plain"],
        "Sidebar surface style.",
    ),
    choice(
        "sidebar.density",
        "default",
        &["compact", "default", "loose"],
        "Sidebar tab and control spacing.",
    ),
    choice(
        "sidebar.color_scheme",
        "ff",
        &["dark", "light", "sys", "ff"],
        "Sidebar palette: dark, light, system, or browser theme.",
    ),
    choice(
        "tabs.url_in_tooltip",
        "full",
        &["full", "stripped", "none"],
        "URL detail in tab tooltips.",
    ),
    boolean(
        "tabs.container_in_tooltip",
        true,
        "Include the container name in tab tooltips.",
    ),
    boolean(
        "tabs.force_update_tooltip",
        false,
        "Update tab tooltip details without waiting for the tooltip delay.",
    ),
    boolean(
        "tabs.preview",
        false,
        "Show a WebKit image preview on tab hover.",
    ),
    choice(
        "tabs.preview_mode",
        "p",
        &["p", "i"],
        "Tab preview mode: popup (p) or inline (i).",
    ),
    choice(
        "tabs.preview_popup_fallback",
        "i",
        &["i", "n"],
        "When the popup cannot fit, use inline (i) or no preview (n).",
    ),
    integer(
        "tabs.preview_inline_height",
        0,
        0,
        600,
        "Inline preview height in logical px; 0 uses the image aspect ratio.",
    ),
    integer(
        "tabs.preview_popup_width",
        280,
        100,
        800,
        "Popup preview width in logical px.",
    ),
    integer(
        "tabs.preview_title",
        2,
        0,
        4,
        "Maximum title lines in the popup preview; 0 hides the title.",
    ),
    integer(
        "tabs.preview_url",
        1,
        0,
        4,
        "Maximum URL lines in the popup preview; 0 hides the URL.",
    ),
    choice(
        "tabs.preview_side",
        "right",
        &["left", "right"],
        "Side of the page to anchor the popup preview to.",
    ),
    integer(
        "tabs.preview_delay",
        450,
        0,
        5000,
        "Tab preview hover delay in milliseconds.",
    ),
    boolean(
        "tabs.preview_follow_mouse",
        true,
        "Move the preview vertically with the pointer within the hovered tab.",
    ),
    integer(
        "tabs.preview_offset_y",
        0,
        -500,
        500,
        "Vertical popup preview offset in logical px.",
    ),
    integer(
        "tabs.preview_offset_x",
        0,
        -500,
        500,
        "Horizontal popup preview offset in logical px.",
    ),
    integer(
        "tabs.preview_crop_right",
        0,
        0,
        100,
        "Logical pixels to crop from the right of the popup image.",
    ),
    boolean(
        "tabs.unread_mark",
        false,
        "Mark tabs opened in the background until they are selected.",
    ),
    boolean(
        "tabs.badge",
        true,
        "Show tab badges matched by the badge rules.",
    ),
    text(
        "tabs.badge_rules",
        "minIdleTime:5000; urgent",
        "One badge rule per line. Separate options with semicolon and space. Shift+Enter inserts a line.",
    ),
    boolean("tabs.colorize", false, "Tint tabs by their source."),
    choice(
        "tabs.colorize_source",
        "domain",
        &["domain", "container"],
        "Color source for individual tabs.",
    ),
    boolean(
        "tabs.colorize_branches",
        false,
        "Tint each tab branch by its root's URL or domain.",
    ),
    choice(
        "tabs.colorize_branches_source",
        "url",
        &["url", "domain"],
        "Color source for branches.",
    ),
    boolean(
        "tabs.inherit_custom_color",
        true,
        "Use the closest ancestor tab's custom color when the tab has none.",
    ),
    boolean(
        "tabs.close_undo_notification",
        true,
        "Show an Undo notification when closing multiple tabs together.",
    ),
    panel_container_pref(PANEL_CONTAINER_PREFS[0]),
    panel_container_pref(PANEL_CONTAINER_PREFS[1]),
    panel_container_pref(PANEL_CONTAINER_PREFS[2]),
    panel_container_pref(PANEL_CONTAINER_PREFS[3]),
    PrefEntry {
        name: "history.enabled",
        kind: PrefKind::Bool,
        default: PrefValueRef::Bool(true),
        description: "Record page visits in browsing history.",
    },
    PrefEntry {
        name: "history.suggestions",
        kind: PrefKind::Int { min: 0, max: 20 },
        default: PrefValueRef::Int(8),
        description: "Maximum number of history suggestions in the address bar; 0 disables them.",
    },
    PrefEntry {
        name: "omnibox.switch_to_panel",
        kind: PrefKind::Bool,
        default: PrefValueRef::Bool(true),
        description: "Offer Switch to panel actions after the equals sign in the address field.",
    },
    PrefEntry {
        name: "omnibox.switch_to_panel_prefix",
        kind: PrefKind::String,
        default: PrefValueRef::Str(""),
        description: "Optional prefix after the equals sign for Switch to panel queries.",
    },
    PrefEntry {
        name: "omnibox.move_to_panel",
        kind: PrefKind::Bool,
        default: PrefValueRef::Bool(true),
        description: "Offer Move tab to panel actions after the equals sign in the address field.",
    },
    PrefEntry {
        name: "omnibox.move_to_panel_prefix",
        kind: PrefKind::String,
        default: PrefValueRef::Str(""),
        description: "Optional prefix after the equals sign for Move tab to panel queries.",
    },
    PrefEntry {
        name: "privacy.tracking_prevention",
        kind: PrefKind::Bool,
        default: PrefValueRef::Bool(true),
        description: "Enable WebKit Intelligent Tracking Prevention for each session.",
    },
    PrefEntry {
        name: "search.default_engine",
        kind: PrefKind::Choice(SEARCH_ENGINES),
        default: PrefValueRef::Str("b"),
        description: "Search-engine shortcut used for searches without an explicit shortcut.",
    },
    PrefEntry {
        name: "search.bar_mode",
        kind: PrefKind::Choice(&["dynamic", "static", "none"]),
        default: PrefValueRef::Str("dynamic"),
        description: "Sidebar search bar: show on Ctrl+F, always show, or disable.",
    },
    PrefEntry {
        name: "search.panel_switch",
        kind: PrefKind::Choice(&["same_type", "any", "none"]),
        default: PrefValueRef::Str("same_type"),
        description: "Keep the sidebar query when switching to same-type panels, any panel, or no other panel.",
    },
    PrefEntry {
        name: "search.tab_switch",
        kind: PrefKind::Bool,
        default: PrefValueRef::Bool(false),
        description: "Keep searching after activating a tab result.",
    },
    PrefEntry {
        name: "search.input_timeout",
        kind: PrefKind::Int { min: 0, max: 1500 },
        default: PrefValueRef::Int(300),
        description: "Milliseconds to wait after typing before updating sidebar results; 0 updates immediately.",
    },
    PrefEntry {
        name: "search.bookmarks_shortcut",
        kind: PrefKind::String,
        default: PrefValueRef::Str(""),
        description: "While searching, switch to or from Bookmarks (for example Ctrl+B); empty disables the shortcut.",
    },
    PrefEntry {
        name: "search.history_shortcut",
        kind: PrefKind::String,
        default: PrefValueRef::Str(""),
        description: "While searching, switch to or from History (for example Ctrl+H); empty disables the shortcut.",
    },
    PrefEntry {
        name: "search.menu_trigger",
        kind: PrefKind::Bool,
        default: PrefValueRef::Bool(false),
        description: "Keep searching after a tab or bookmark result menu action.",
    },
    PrefEntry {
        name: "sidebar.hide_empty_panels",
        kind: PrefKind::Bool,
        default: PrefValueRef::Bool(true),
        description: "Hide sidebar panels that have no tabs.",
    },
    PrefEntry {
        name: "sidebar.wheel_switches_panels",
        kind: PrefKind::Bool,
        default: PrefValueRef::Bool(true),
        description: "Switch sidebar panels when the pointer wheel is used over the panel bar.",
    },
    PrefEntry {
        name: "tabs.close_folded_branch",
        kind: PrefKind::Bool,
        default: PrefValueRef::Bool(true),
        description: "Close a folded tab's branch when its parent tab is closed.",
    },
    PrefEntry {
        name: "tabs.new_tab_position",
        kind: PrefKind::Choice(TAB_POSITIONS),
        default: PrefValueRef::Str("start"),
        description: "Position for new tabs that do not have an opener tab.",
    },
    PrefEntry {
        name: "tabs.opened_from_page",
        kind: PrefKind::Choice(OPENED_FROM_PAGE),
        default: PrefValueRef::Str("sibling"),
        description: "Place tabs opened from a page after its branch or as its last child.",
    },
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
}

impl Prefs {
    pub fn load(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref().to_path_buf();
        let contents = match fs::read_to_string(&path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(format!("read {}: {error}", path.display())),
        };
        let values = parse_preferences(&contents, &path)?;
        Ok(Self {
            path,
            modified: values,
            defaults: default_values(),
        })
    }

    pub fn default_path() -> PathBuf {
        if let Some(config_home) = env::var_os("XDG_CONFIG_HOME") {
            return PathBuf::from(config_home).join("browser/prefs.toml");
        }
        env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".config/browser/prefs.toml")
    }

    pub fn get(&self, name: &str) -> &PrefValue {
        self.modified
            .get(name)
            .or_else(|| find_pref(name).map(|_| self.default_value(name)))
            .unwrap_or_else(|| panic!("unregistered preference: {name}"))
    }

    pub fn bool(&self, name: &str) -> bool {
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
        validate_value(pref, &value)?;
        let mut modified = self.modified.clone();
        if value == pref.default.to_value() {
            modified.remove(name);
        } else {
            modified.insert(name.to_owned(), value);
        }
        write_preferences(&self.path, &modified)?;
        self.modified = modified;
        Ok(())
    }

    pub fn reset(&mut self, name: &str) -> Result<(), String> {
        find_pref(name).ok_or_else(|| format!("unregistered preference: {name}"))?;
        let mut modified = self.modified.clone();
        modified.remove(name);
        write_preferences(&self.path, &modified)?;
        self.modified = modified;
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
        let mut rows: Vec<_> = PREFS
            .iter()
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

    fn default_value(&self, name: &str) -> &PrefValue {
        self.defaults
            .get(name)
            .expect("every registered preference has a default")
    }
}

fn find_pref(name: &str) -> Option<&'static PrefEntry> {
    PREFS.iter().find(|pref| pref.name == name)
}

fn default_values() -> BTreeMap<String, PrefValue> {
    PREFS
        .iter()
        .map(|pref| (pref.name.to_owned(), pref.default.to_value()))
        .collect()
}

fn parse_preferences(contents: &str, path: &Path) -> Result<BTreeMap<String, PrefValue>, String> {
    if contents.is_empty() {
        return Ok(BTreeMap::new());
    }
    let document: toml::Value = contents
        .parse()
        .map_err(|error| format!("parse {}: {error}", path.display()))?;
    let Some(table) = document.as_table() else {
        return Err(format!("parse {}: expected a TOML table", path.display()));
    };
    let mut flattened = BTreeMap::new();
    flatten_table(table, "", &mut flattened);
    Ok(flattened
        .into_iter()
        .filter_map(|(name, raw)| load_value(&name, &raw))
        .collect())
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
    if let Err(error) = validate_value(pref, &value) {
        log::warn!("invalid preference {name:?}: {error}; using default");
        return None;
    }
    if value == pref.default.to_value() {
        return None;
    }
    Some((name.to_owned(), value))
}

fn validate_value(pref: &PrefEntry, value: &PrefValue) -> Result<(), String> {
    match (pref.kind, value) {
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

fn write_preferences(path: &Path, values: &BTreeMap<String, PrefValue>) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent).map_err(|error| format!("create {}: {error}", parent.display()))?;
    let contents = serialize_preferences(values)?;
    let temp_path = temporary_path(path);
    write_and_replace(path, &temp_path, contents.as_bytes())
}

fn serialize_preferences(values: &BTreeMap<String, PrefValue>) -> Result<String, String> {
    let mut table = toml::Table::new();
    for (name, value) in values {
        let raw = match value {
            PrefValue::Bool(value) => toml::Value::Boolean(*value),
            PrefValue::Int(value) => toml::Value::Integer(*value),
            PrefValue::Str(value) => toml::Value::String(value.clone()),
        };
        table.insert(name.clone(), raw);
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
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("system clock before Unix epoch")
                .as_nanos();
            let path = env::temp_dir().join(format!("browser-prefs-{}-{now}", std::process::id()));
            fs::create_dir_all(&path).expect("create test directory");
            Self(path)
        }

        fn prefs_path(&self) -> PathBuf {
            self.0.join("browser/prefs.toml")
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).expect("remove test directory");
        }
    }

    #[test]
    fn defaults_are_available_without_a_file() {
        let temp = TempDir::new();
        let prefs = Prefs::load(temp.prefs_path()).unwrap();
        assert_eq!(prefs.str("search.default_engine"), "b");
        assert_eq!(prefs.int("history.suggestions"), 8);
        assert!(prefs.bool("history.enabled"));
        assert!(!prefs.is_modified("history.enabled"));
    }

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
            .set("history.enabled", PrefValue::Bool(false))
            .unwrap();
        prefs
            .set("history.suggestions", PrefValue::Int(12))
            .unwrap();
        let contents = fs::read_to_string(&path).unwrap();
        assert!(contents.contains("\"history.enabled\" = false"));
        assert!(contents.contains("\"history.suggestions\" = 12"));
        assert!(!contents.contains("search.default_engine"));
        let reloaded = Prefs::load(&path).unwrap();
        assert!(!reloaded.bool("history.enabled"));
        assert_eq!(reloaded.int("history.suggestions"), 12);
    }

    #[test]
    fn failed_temp_creation_preserves_existing_file() {
        let temp = TempDir::new();
        let path = temp.0.join("prefs.toml");
        let temp_path = temp.0.join("prefs.tmp");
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
        let path = temp.0.join("prefs.toml");
        let temp_path = temp.0.join("prefs.tmp");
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
            .set("history.enabled", PrefValue::Bool(false))
            .unwrap();
        prefs.reset("history.enabled").unwrap();
        assert!(
            !fs::read_to_string(path)
                .unwrap()
                .contains("history.enabled")
        );
        assert!(prefs.bool("history.enabled"));
        assert!(!prefs.is_modified("history.enabled"));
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
                .set("history.suggestions", PrefValue::Int(21))
                .is_err()
        );
        assert_eq!(prefs.str("search.default_engine"), "b");
        assert_eq!(prefs.int("history.suggestions"), 8);
    }

    #[test]
    fn ignores_unknown_keys_and_wrongly_typed_values() {
        let temp = TempDir::new();
        let path = temp.prefs_path();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(
            &path,
            "\"history.enabled\" = 17\n\"unknown.option\" = true\n",
        )
        .unwrap();
        let prefs = Prefs::load(path).unwrap();
        assert!(prefs.bool("history.enabled"));
        assert!(!prefs.is_modified("history.enabled"));
    }

    #[test]
    fn rows_filter_case_insensitively_and_report_modified_values() {
        let temp = TempDir::new();
        let mut prefs = Prefs::load(temp.prefs_path()).unwrap();
        prefs
            .set("history.enabled", PrefValue::Bool(false))
            .unwrap();
        let rows = prefs.rows("HISTORY.");
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].name, "history.enabled");
        assert_eq!(rows[0].kind, PrefKind::Bool);
        assert_eq!(rows[0].value_text, "false");
        assert!(rows[0].modified);
        assert_eq!(rows[1].kind, PrefKind::Int { min: 0, max: 20 });
        assert!(!rows[1].modified);
        let choices = prefs.rows("tabs.new_tab_position");
        assert_eq!(choices[0].kind, PrefKind::Choice(&["start", "end"]));
    }

    #[test]
    fn toggle_changes_boolean_preference() {
        let temp = TempDir::new();
        let mut prefs = Prefs::load(temp.prefs_path()).unwrap();
        prefs.toggle("history.enabled").unwrap();
        assert!(!prefs.bool("history.enabled"));
        prefs.toggle("history.enabled").unwrap();
        assert!(prefs.bool("history.enabled"));
        assert!(!prefs.is_modified("history.enabled"));
    }
}
