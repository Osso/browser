//! Local, versioned JSON backups over registered preference categories.

use serde::{Deserialize, Serialize};

#[path = "config_backup_assets.rs"]
mod assets;

#[cfg(feature = "containers")]
use crate::containers::Containers;
#[cfg(feature = "containers")]
use assets::load_containers;
use assets::{DecodedFavicons, Favicons, decode_favicons, read_favicons, restore_favicons};

use super::super::{
    BTreeMap, Changes, PanelLayout, Path, PrefEntry, PrefValue, Prefs, entries, find_pref,
    shortcuts, validate_value, write_preferences,
};

const VERSION: u32 = 1;
#[cfg(feature = "panels")]
const LAYOUT: &str = "Sidebar layout";
const STYLE: &str = "Styles";
const SETTINGS: &str = "Settings";
const SHORTCUTS: &str = "Shortcuts";
#[cfg(feature = "containers")]
const CONTAINERS: &str = "Containers";
const MENUS: &str = "Menus";
const FAVICONS: &str = "Favicons";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Backup {
    version: u32,
    sections: BTreeMap<String, SavedSection>,
}

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct SavedSection {
    preferences: BTreeMap<String, toml::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg(feature = "panels")]
    layout: Option<PanelLayout>,
    #[cfg(feature = "containers")]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    containers: Option<Containers>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    favicons: Option<Favicons>,
}

#[derive(Default)]
struct RestoredAssets {
    #[cfg(feature = "containers")]
    containers: Option<Containers>,
    favicons: Option<DecodedFavicons>,
}

impl Prefs {
    pub const BACKUP_CATEGORIES: &'static [&'static str] = &[
        SETTINGS,
        #[cfg(feature = "panels")]
        LAYOUT,
        STYLE,
        SHORTCUTS,
        #[cfg(feature = "containers")]
        CONTAINERS,
        MENUS,
        FAVICONS,
    ];

    pub fn local_path(&self) -> &Path {
        &self.path
    }

    pub fn export_backup(&self, categories: &[&str], session: &Path) -> Result<String, String> {
        check_categories(categories)?;
        let sections = categories
            .iter()
            .map(|&category| Ok((category.to_owned(), self.export_section(category, session)?)))
            .collect::<Result<_, String>>()?;
        serde_json::to_string_pretty(&Backup {
            version: VERSION,
            sections,
        })
        .map_err(|error| format!("Encode backup: {error}"))
    }

    fn export_section(&self, category: &str, session: &Path) -> Result<SavedSection, String> {
        let preferences = if category == SHORTCUTS {
            shortcuts::write_keys(&self.shortcuts)
        } else {
            entries()
                .filter(|entry| category_of(entry) == category)
                .filter_map(|entry| {
                    let value = self.modified.get(entry.name)?;
                    Some((entry.name.to_owned(), value.to_toml()))
                })
                .collect()
        };
        #[cfg(feature = "panels")]
        let layout = (category == LAYOUT).then(|| self.panel_layout.clone());
        #[cfg(feature = "containers")]
        let containers = (category == CONTAINERS)
            .then(|| load_containers(&self.path))
            .transpose()?;
        let favicons = (category == FAVICONS)
            .then(|| read_favicons(session))
            .transpose()?;
        Ok(SavedSection {
            preferences,
            #[cfg(feature = "panels")]
            layout,
            #[cfg(feature = "containers")]
            containers,
            favicons,
        })
    }

    pub fn restore_backup(
        &mut self,
        text: &str,
        categories: &[&str],
        session: &Path,
    ) -> Result<Vec<String>, String> {
        check_categories(categories)?;
        let mut backup = Backup::parse(text)?;
        let mut new_values = self.modified.clone();
        let mut layout = self.panel_layout.clone();
        let mut shortcuts = self.shortcuts.clone();
        let mut data = RestoredAssets::default();
        for &category in categories {
            let section = backup
                .sections
                .remove(category)
                .ok_or_else(|| format!("The backup has no {category} section."))?;
            if category == SHORTCUTS {
                shortcuts = section.into_shortcuts()?;
            } else {
                section.apply(category, &mut new_values, &mut layout, &mut data)?;
            }
        }
        let restored = data.names();
        data.save(&self.path, session)?;
        let changed = self.changed_preference_names(&new_values);
        if !changed.is_empty() || layout != self.panel_layout || shortcuts != self.shortcuts {
            write_preferences(&self.path, &new_values, &layout, &shortcuts)
                .map_err(|error| format!("{error}{restored}"))?;
        }
        self.modified = new_values;
        self.panel_layout = layout;
        self.shortcuts = shortcuts;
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
    fn into_shortcuts(self) -> Result<Changes, String> {
        self.preferences
            .into_iter()
            .map(|(name, value)| {
                let id = name
                    .strip_prefix(shortcuts::PREFIX)
                    .ok_or_else(|| format!("Unknown preference {name:?} in {SHORTCUTS}."))?;
                let keys =
                    shortcuts::read_keys(&value).map_err(|error| format!("{name}: {error}"))?;
                Ok((id.to_owned(), keys))
            })
            .collect()
    }

    fn apply(
        self,
        category: &str,
        values: &mut BTreeMap<String, PrefValue>,
        #[cfg(feature = "panels")] layout: &mut PanelLayout,
        #[cfg(not(feature = "panels"))] _layout: &mut PanelLayout,
        data: &mut RestoredAssets,
    ) -> Result<(), String> {
        #[cfg(feature = "containers")]
        data.inspect(category, self.containers, self.favicons)?;
        #[cfg(not(feature = "containers"))]
        data.inspect(category, self.favicons)?;
        #[cfg(feature = "panels")]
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
                PrefValue::from_toml(&value).ok_or_else(|| format!("{name}: wrong value type"))?;
            validate_value(entry, &value).map_err(|error| format!("{name}: {error}"))?;
            if value != entry.default.to_value() {
                values.insert(name, value);
            }
        }
        Ok(())
    }
}

impl RestoredAssets {
    fn inspect(
        &mut self,
        category: &str,
        #[cfg(feature = "containers")] containers: Option<Containers>,
        favicons: Option<Favicons>,
    ) -> Result<(), String> {
        #[cfg(feature = "containers")]
        if containers.is_some() != (category == CONTAINERS) {
            return Err(format!("Invalid container data in {category}."));
        }
        if favicons.is_some() != (category == FAVICONS) {
            return Err(format!("Invalid favicon data in {category}."));
        }
        #[cfg(feature = "containers")]
        if let Some(mut config) = containers {
            config.validate()?;
            self.containers = Some(config);
        }
        if let Some(icons) = favicons {
            self.favicons = Some(decode_favicons(icons)?);
        }
        Ok(())
    }

    /// Tells after a later error what is already in place.
    fn names(&self) -> &'static str {
        #[cfg(feature = "containers")]
        let has_containers = self.containers.is_some();
        #[cfg(not(feature = "containers"))]
        let has_containers = false;
        match (has_containers, self.favicons.is_some()) {
            (true, true) => ". The containers and icons are restored.",
            (true, false) => ". The containers are restored.",
            (false, true) => ". The icons are restored.",
            (false, false) => "",
        }
    }

    fn save(self, preferences: &Path, session: &Path) -> Result<(), String> {
        if let Some(icons) = self.favicons {
            restore_favicons(session, icons)?;
        }
        #[cfg(feature = "containers")]
        if let Some(mut config) = self.containers {
            let current = load_containers(preferences)?;
            config.preserve_generated_ids(&current);
            config.ensure_agent();
            config.save(&preferences.with_file_name("containers.toml"))?;
        }
        #[cfg(not(feature = "containers"))]
        let _ = preferences;
        Ok(())
    }
}

fn category_of(entry: &PrefEntry) -> &'static str {
    match entry.name {
        "sidebar.style_variables" | "sidebar.group_style_variables" => STYLE,
        #[cfg(feature = "panels")]
        "sidebar.nav_layout" => LAYOUT,
        #[cfg(feature = "panels")]
        name if name.starts_with("panels.") => LAYOUT,
        name if name.starts_with("menu.") => MENUS,
        #[cfg(feature = "containers")]
        name if name.starts_with("containers.") => CONTAINERS,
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
    #[cfg(feature = "containers")]
    use super::CONTAINERS;
    use super::{FAVICONS, MENUS, PrefValue, Prefs, SETTINGS, STYLE};
    #[cfg(feature = "panels")]
    use super::{LAYOUT, SHORTCUTS, category_of, find_pref};

    #[test]
    #[cfg(feature = "panels")]
    fn preferences_fall_into_their_backup_categories() {
        for (name, category) in [
            ("sidebar.style_variables", STYLE),
            ("sidebar.nav_layout", LAYOUT),
            #[cfg(feature = "containers")]
            ("panels.reddit.default_container", LAYOUT),
            ("menu.tab_layout", MENUS),
            ("tabs.badge", SETTINGS),
        ] {
            assert_eq!(category_of(find_pref(name).unwrap()), category, "{name}");
        }
    }
    #[cfg(feature = "containers")]
    use crate::containers::{Container, Containers};
    #[cfg(feature = "panels")]
    use crate::panel_layout::Panel;
    #[cfg(feature = "panels")]
    use serde_json::{Value, json};
    use std::path::Path;

    #[test]
    #[cfg(feature = "panels")]
    fn restoring_the_layout_section_rewrites_a_layout_only_change() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("prefs.toml");
        let mut prefs = Prefs::load(&path).unwrap();
        let original = prefs.panel_layout().panels().len();
        let backup = prefs.export_backup(&[LAYOUT], Path::new("unused")).unwrap();
        let mut layout = prefs.panel_layout().clone();
        layout.insert(Panel {
            name: "Extra".into(),
            ..Panel::default()
        });
        prefs.save_panel_layout(layout).unwrap();

        assert!(
            prefs
                .restore_backup(&backup, &[LAYOUT], Path::new("unused"))
                .unwrap()
                .is_empty()
        );
        let reloaded = Prefs::load(&path).unwrap();
        assert_eq!(reloaded.panel_layout().panels().len(), original);
    }

    #[test]
    #[cfg(feature = "panels")]
    fn sections_accept_only_their_own_preferences_and_skip_default_values() {
        let directory = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
        let unused = Path::new("unused");
        let mut backup: Value =
            serde_json::from_str(&prefs.export_backup(&[LAYOUT], unused).unwrap()).unwrap();
        let sections = &mut backup["sections"];
        sections[LAYOUT]["preferences"] =
            json!({"sidebar.nav_layout": prefs.str("sidebar.nav_layout")});
        sections[STYLE] =
            json!({"preferences": {"sidebar.group_style_variables": "--frame-bg: #111;"}});
        sections[SHORTCUTS] = json!({"preferences": {"shortcuts.fold_branch": "alt-f"}});
        // The default value restores as "not modified".
        sections[SETTINGS] = json!({"preferences": {"tabs.preview": prefs.bool("tabs.preview")}});
        let text = backup.to_string();

        prefs
            .restore_backup(&text, &[LAYOUT, STYLE, SHORTCUTS, SETTINGS], unused)
            .unwrap();
        assert_eq!(prefs.shortcuts()["fold_branch"], ["alt-f"]);
        let shortcuts = prefs.export_backup(&[SHORTCUTS], unused).unwrap();
        prefs.save_shortcuts(Default::default()).unwrap();
        prefs
            .restore_backup(&shortcuts, &[SHORTCUTS], unused)
            .unwrap();
        assert_eq!(prefs.shortcuts()["fold_branch"], ["alt-f"]);
        assert_eq!(
            prefs.str("sidebar.group_style_variables"),
            "--frame-bg: #111;"
        );
        assert!(!prefs.is_modified("tabs.preview"));
        assert!(!prefs.is_modified("sidebar.nav_layout"));
        assert!(prefs.restore_backup(&text, &["Bogus"], unused).is_err());
        assert!(prefs.export_backup(&["Bogus"], unused).is_err());
    }

    #[test]
    #[cfg(feature = "panels")]
    fn misplaced_missing_and_invalid_layouts_and_shortcuts_are_rejected() {
        let directory = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
        let unused = Path::new("unused");
        let exported: Value =
            serde_json::from_str(&prefs.export_backup(&[LAYOUT], unused).unwrap()).unwrap();
        let layout = exported["sections"][LAYOUT]["layout"].clone();
        let restore = |prefs: &mut Prefs, category: &str, section: Value| {
            let backup = json!({"version": 1, "sections": {category: section}});
            prefs.restore_backup(&backup.to_string(), &[category], unused)
        };
        let error = restore(
            &mut prefs,
            SETTINGS,
            json!({"preferences": {}, "layout": layout}),
        );
        assert_eq!(error.unwrap_err(), "Unexpected sidebar layout in Settings.");
        let error = restore(&mut prefs, LAYOUT, json!({"preferences": {}}));
        assert_eq!(
            error.unwrap_err(),
            "The Sidebar layout section is missing panel data."
        );
        let mut invalid = layout.clone();
        invalid["next_id"] = json!(0);
        let error = restore(
            &mut prefs,
            LAYOUT,
            json!({"preferences": {}, "layout": invalid}),
        );
        assert!(error.is_err());
        for wrong in [
            json!({"preferences": {"tabs.badge": true}}),
            json!({"preferences": {"shortcuts.fold_branch": 3}}),
        ] {
            assert!(restore(&mut prefs, SHORTCUTS, wrong).is_err());
        }
        assert!(prefs.shortcuts().is_empty());
    }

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
        let backup = prefs
            .export_backup(&[SETTINGS, STYLE], Path::new("unused"))
            .unwrap();
        assert!(prefs.export_backup(&[], Path::new("unused")).is_err());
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
        prefs
            .restore_backup(&backup, &[SETTINGS], Path::new("unused"))
            .unwrap();
        let reloaded = Prefs::load(path).unwrap();
        assert!(reloaded.bool("tabs.preview"));
        assert!(!reloaded.bool("tabs.unread_mark"));
        assert_eq!(reloaded.str("sidebar.style_variables"), "--frame-bg: #222;");
    }

    #[cfg(feature = "containers")]
    #[test]
    fn independently_restores_menu_container_and_favicon_data() {
        let root = tempfile::tempdir().unwrap();
        let settings = root.path().join("prefs.toml");
        let container_path = settings.with_file_name("containers.toml");
        let session = root.path().join("session.json");
        let mut prefs = Prefs::load(&settings).unwrap();
        let mut containers = Containers::default();
        let id = containers
            .edit(Container {
                name: "Work".into(),
                ..Container::draft()
            })
            .unwrap();
        containers.save(&container_path).unwrap();
        prefs
            .set("menu.show_disabled", PrefValue::Bool(false))
            .unwrap();
        prefs
            .set("containers.sort_by_name", PrefValue::Bool(true))
            .unwrap();
        let png = test_icon();
        let key = crate::session::cache_favicon(&session, &png).unwrap();
        let icon_path = crate::session::favicon_path(&session, &key).unwrap();
        let backup = prefs
            .export_backup(&[MENUS, CONTAINERS, FAVICONS], &session)
            .unwrap();

        let retired = containers
            .edit(Container {
                name: "Retired".into(),
                ..Container::draft()
            })
            .unwrap();
        containers.remove(&retired).unwrap();
        containers.remove(&id).unwrap();
        containers.save(&container_path).unwrap();
        prefs.reset("menu.show_disabled").unwrap();
        prefs.reset("containers.sort_by_name").unwrap();
        prefs.set("tabs.preview", PrefValue::Bool(true)).unwrap();
        std::fs::remove_file(&icon_path).unwrap();
        prefs
            .restore_backup(&backup, &[CONTAINERS], &session)
            .unwrap();
        let mut saved = Containers::load_or_create(&container_path).unwrap();
        assert_eq!(saved.find(&id).unwrap().name, "Work");
        let new_id = saved
            .edit(Container {
                name: "New".into(),
                ..Container::draft()
            })
            .unwrap();
        assert_ne!(
            new_id, retired,
            "restoring the backup must not reuse retired storage"
        );
        // Container preferences travel with the Containers section, not Menus.
        assert!(prefs.bool("containers.sort_by_name"));
        assert!(prefs.bool("menu.show_disabled"));
        assert!(!icon_path.exists());

        prefs
            .restore_backup(&backup, &[MENUS, FAVICONS], &session)
            .unwrap();
        assert_eq!(std::fs::read(icon_path).unwrap(), png);
        let reloaded = Prefs::load(&settings).unwrap();
        assert!(!reloaded.bool("menu.show_disabled"));
        assert!(reloaded.bool("tabs.preview"));
    }

    #[test]
    fn restoring_favicons_repairs_a_corrupt_cached_icon() {
        let root = tempfile::tempdir().unwrap();
        let prefs_path = root.path().join("prefs.toml");
        let session = root.path().join("session.json");
        let mut prefs = Prefs::load(&prefs_path).unwrap();
        let png = test_icon();
        let key = crate::session::cache_favicon(&session, &png).unwrap();
        let icon = crate::session::favicon_path(&session, &key).unwrap();
        let backup = prefs.export_backup(&[FAVICONS], &session).unwrap();
        std::fs::write(&icon, b"truncated cache entry").unwrap();

        prefs
            .restore_backup(&backup, &[FAVICONS], &session)
            .unwrap();

        assert_eq!(std::fs::read(&icon).unwrap(), png);
        assert_eq!(prefs.export_backup(&[FAVICONS], &session).unwrap(), backup);
    }

    fn test_icon() -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 1, 1);
        encoder.set_color(png::ColorType::Rgb);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&[17, 20, 23])
            .unwrap();
        bytes
    }

    #[test]
    fn misplaced_favicons_reject_the_restore_without_applying_an_earlier_section() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("prefs.toml");
        let session = directory.path().join("session.json");
        let mut prefs = Prefs::load(&path).unwrap();
        prefs.set("tabs.preview", PrefValue::Bool(true)).unwrap();
        let before = std::fs::read(&path).unwrap();
        let backup = r#"{
            "version": 1,
            "sections": {
                "Settings": {"preferences": {"tabs.preview": false}},
                "Menus": {"preferences": {}, "favicons": {}}
            }
        }"#;

        let error = prefs
            .restore_backup(backup, &[SETTINGS, MENUS], &session)
            .unwrap_err();
        assert_eq!(error, "Invalid favicon data in Menus.");
        assert!(prefs.bool("tabs.preview"));
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert!(!session.with_file_name("session-icons").exists());
    }

    #[test]
    fn a_bad_favicon_digest_blocks_the_entire_selected_restore() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("prefs.toml");
        let session = root.path().join("session.json");
        let mut prefs = Prefs::load(&path).unwrap();
        prefs.set("tabs.preview", PrefValue::Bool(true)).unwrap();
        let key = crate::session::cache_favicon(&session, &test_icon()).unwrap();
        let text = prefs
            .export_backup(&[SETTINGS, FAVICONS], &session)
            .unwrap();
        let mut backup: serde_json::Value = serde_json::from_str(&text).unwrap();
        let sections = &mut backup["sections"];
        sections[SETTINGS]["preferences"]["tabs.preview"] = false.into();
        let icons = sections[FAVICONS]["favicons"].as_object_mut().unwrap();
        let image = icons[&key].clone();
        assert!(icons.insert("ff".repeat(32), image).is_none());
        let cache = session.with_file_name("session-icons");
        std::fs::remove_dir_all(&cache).unwrap();
        let before = std::fs::read(&path).unwrap();

        let error = prefs
            .restore_backup(&backup.to_string(), &[SETTINGS, FAVICONS], &session)
            .unwrap_err();
        assert!(error.contains("matching SHA-256 key"), "{error}");
        assert!(prefs.bool("tabs.preview"));
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert!(!cache.exists());
    }

    #[test]
    fn missing_selected_section_prevents_earlier_settings_and_favicon_restore() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("prefs.toml");
        let session = directory.path().join("session.json");
        let mut prefs = Prefs::load(&path).unwrap();
        prefs.set("tabs.preview", PrefValue::Bool(false)).unwrap();
        let key = crate::session::cache_favicon(&session, &test_icon()).unwrap();
        let backup = prefs
            .export_backup(&[SETTINGS, FAVICONS], &session)
            .unwrap();
        let icon = crate::session::favicon_path(&session, &key).unwrap();
        std::fs::remove_file(&icon).unwrap();
        prefs.set("tabs.preview", PrefValue::Bool(true)).unwrap();
        let before = std::fs::read(&path).unwrap();

        let error = prefs
            .restore_backup(&backup, &[SETTINGS, FAVICONS, MENUS], &session)
            .unwrap_err();
        assert_eq!(error, "The backup has no Menus section.");
        assert!(prefs.bool("tabs.preview"));
        assert_eq!(std::fs::read(&path).unwrap(), before);
        assert!(!icon.exists());
    }

    #[test]
    fn unsupported_version_rejects_restore_without_changing_preferences() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("prefs.toml");
        let session = directory.path().join("session.json");
        let mut prefs = Prefs::load(&path).unwrap();
        prefs.set("tabs.preview", PrefValue::Bool(true)).unwrap();
        let before = std::fs::read(&path).unwrap();
        let backup =
            r#"{"version":2,"sections":{"Settings":{"preferences":{"tabs.preview":false}}}}"#;

        let error = prefs
            .restore_backup(backup, &[SETTINGS], &session)
            .unwrap_err();
        assert_eq!(error, "Unsupported backup version 2.");
        assert!(prefs.bool("tabs.preview"));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }

    #[test]
    fn malformed_selected_values_leave_file_and_live_preferences_unchanged() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("prefs.toml");
        let mut prefs = Prefs::load(&path).unwrap();
        prefs.set("tabs.preview", PrefValue::Bool(true)).unwrap();
        let before = std::fs::read(&path).unwrap();
        let backup = r#"{"version":1,"sections":{"Settings":{"preferences":{"tabs.preview":false,"tabs.title_lines_max":-4}}}}"#;
        assert!(
            prefs
                .restore_backup(backup, &[SETTINGS], Path::new("unused"))
                .is_err()
        );
        assert!(prefs.bool("tabs.preview"));
        assert_eq!(std::fs::read(&path).unwrap(), before);
    }
}
