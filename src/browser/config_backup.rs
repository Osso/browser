//! Local, versioned JSON backups over registered preference categories.

use serde::{Deserialize, Serialize};

use super::super::{
    BTreeMap, PanelLayout, Path, PrefEntry, PrefKind, PrefValue, Prefs, entries, find_pref,
    normalize_value, shortcuts, write_preferences,
};

const VERSION: u32 = 1;
const LAYOUT: &str = "Sidebar layout";
const STYLE: &str = "Styles";
const SETTINGS: &str = "Settings";
const SHORTCUTS: &str = "Shortcuts";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Backup {
    version: u32,
    sections: BTreeMap<String, SavedSection>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SavedSection {
    preferences: BTreeMap<String, Scalar>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    layout: Option<PanelLayout>,
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Scalar {
    Bool(bool),
    Int(i64),
    Text(String),
}

impl From<PrefValue> for Scalar {
    fn from(value: PrefValue) -> Self {
        match value {
            PrefValue::Bool(value) => Self::Bool(value),
            PrefValue::Int(value) => Self::Int(value),
            PrefValue::Str(value) => Self::Text(value),
        }
    }
}

impl From<Scalar> for PrefValue {
    fn from(value: Scalar) -> Self {
        match value {
            Scalar::Bool(value) => Self::Bool(value),
            Scalar::Int(value) => Self::Int(value),
            Scalar::Text(value) => Self::Str(value),
        }
    }
}

impl Prefs {
    pub const BACKUP_CATEGORIES: [&str; 4] = [SETTINGS, LAYOUT, STYLE, SHORTCUTS];

    pub fn local_path(&self) -> &Path {
        &self.path
    }

    pub fn export_backup(&self, categories: &[&str]) -> Result<String, String> {
        check_categories(categories)?;
        let sections = categories
            .iter()
            .map(|&category| (category.to_owned(), self.export_section(category)))
            .collect();
        serde_json::to_string_pretty(&Backup {
            version: VERSION,
            sections,
        })
        .map_err(|error| format!("Encode backup: {error}"))
    }

    fn export_section(&self, category: &str) -> SavedSection {
        let preferences = entries()
            .filter(|entry| category_of(entry) == category)
            .filter_map(|entry| {
                let value = self.modified.get(entry.name)?;
                Some((entry.name.to_owned(), value.clone().into()))
            })
            .collect();
        let layout = (category == LAYOUT).then(|| self.panel_layout.clone());
        SavedSection {
            preferences,
            layout,
        }
    }

    pub fn restore_backup(
        &mut self,
        text: &str,
        categories: &[&str],
    ) -> Result<Vec<String>, String> {
        check_categories(categories)?;
        let mut backup = Backup::parse(text)?;
        let mut new_values = self.modified.clone();
        let mut layout = self.panel_layout.clone();
        for &category in categories {
            let section = backup
                .sections
                .remove(category)
                .ok_or_else(|| format!("The backup has no {category} section."))?;
            section.apply(category, &mut new_values, &mut layout)?;
        }
        shortcuts::validate_bindings(&new_values)?;
        let changed = self.changed_preference_names(&new_values);
        write_preferences(&self.path, &new_values, &layout)?;
        self.modified = new_values;
        self.panel_layout = layout;
        Ok(changed)
    }

    fn changed_preference_names(&self, values: &BTreeMap<String, PrefValue>) -> Vec<String> {
        entries()
            .filter(|entry| self.modified.get(entry.name) != values.get(entry.name))
            .map(|entry| entry.name.to_owned())
            .collect()
    }
}

impl Backup {
    fn parse(text: &str) -> Result<Self, String> {
        let backup: Self =
            serde_json::from_str(text).map_err(|error| format!("Read JSON backup: {error}"))?;
        if backup.version != VERSION {
            return Err(format!("Unsupported backup version {}.", backup.version));
        }
        Ok(backup)
    }
}

impl SavedSection {
    fn apply(
        self,
        category: &str,
        values: &mut BTreeMap<String, PrefValue>,
        layout: &mut PanelLayout,
    ) -> Result<(), String> {
        if let Some(next_layout) = self.layout {
            if category != LAYOUT {
                return Err(format!("Unexpected sidebar layout in {category}."));
            }
            next_layout.validate()?;
            *layout = next_layout;
        } else if category == LAYOUT {
            return Err("The Sidebar layout section is missing panel data.".into());
        }
        values.retain(|name, _| find_pref(name).is_none_or(|entry| category_of(entry) != category));
        for (name, value) in self.preferences {
            let entry = find_pref(&name)
                .filter(|entry| category_of(entry) == category)
                .ok_or_else(|| format!("Unknown preference {name:?} in {category}."))?;
            let value =
                normalize_value(entry, value.into()).map_err(|error| format!("{name}: {error}"))?;
            if value != entry.default.to_value() {
                values.insert(name, value);
            }
        }
        Ok(())
    }
}

fn category_of(entry: &PrefEntry) -> &'static str {
    match entry.name {
        "sidebar.style_variables" | "sidebar.group_style_variables" => STYLE,
        "sidebar.nav_layout" => LAYOUT,
        name if name.starts_with("panels.") => LAYOUT,
        _ if entry.kind == PrefKind::Shortcut => SHORTCUTS,
        _ => SETTINGS,
    }
}

fn check_categories(categories: &[&str]) -> Result<(), String> {
    if categories.is_empty() {
        return Err("Select at least one category.".into());
    }
    for &category in categories {
        if !Prefs::BACKUP_CATEGORIES.contains(&category) {
            return Err(format!("Unknown backup category {category:?}."));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn restores_selected_categories_and_preserves_other_categories_across_reload() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("prefs.toml");
        let mut prefs = Prefs::load(&path).unwrap();
        prefs.set("tabs.preview", PrefValue::Bool(true)).unwrap();
        prefs
            .set(
                "sidebar.style_variables",
                PrefValue::Str("--frame-bg: #111;".into()),
            )
            .unwrap();
        let backup = prefs.export_backup(&[SETTINGS, STYLE]).unwrap();
        assert!(prefs.export_backup(&[]).is_err());
        prefs.set("tabs.preview", PrefValue::Bool(false)).unwrap();
        prefs
            .set("tabs.unread_mark", PrefValue::Bool(true))
            .unwrap();
        prefs
            .set(
                "sidebar.style_variables",
                PrefValue::Str("--frame-bg: #222;".into()),
            )
            .unwrap();
        prefs.restore_backup(&backup, &[SETTINGS]).unwrap();
        let reloaded = Prefs::load(path).unwrap();
        assert!(reloaded.bool("tabs.preview"));
        assert!(!reloaded.bool("tabs.unread_mark"));
        assert_eq!(reloaded.str("sidebar.style_variables"), "--frame-bg: #222;");
    }

    #[test]
    fn malformed_selected_values_leave_file_and_live_preferences_unchanged() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("prefs.toml");
        let mut prefs = Prefs::load(&path).unwrap();
        prefs.set("tabs.preview", PrefValue::Bool(true)).unwrap();
        let before = std::fs::read(&path).unwrap();
        let backup = r#"{"version":1,"sections":{"Settings":{"preferences":{"tabs.preview":false,"tabs.title_lines_max":-4}}}}"#;
        assert!(prefs.restore_backup(backup, &[SETTINGS]).is_err());
        assert!(prefs.bool("tabs.preview"));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}
