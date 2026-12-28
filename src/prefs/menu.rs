use std::collections::HashSet;

#[cfg(feature = "containers")]
use regex::Regex;
use serde::{Deserialize, Serialize};

use super::{PrefEntry, boolean, text};

pub(crate) const TAB_LAYOUT: &str = "menu.tab_layout";
#[cfg(feature = "panels")]
pub(crate) const PANEL_LAYOUT: &str = "menu.tab_panel_layout";
#[cfg(feature = "containers")]
pub(crate) const IGNORE_CONTAINERS: &str = "menu.ignore_containers";

#[cfg(feature = "bookmarks")]
pub(crate) const BOOKMARK_LAYOUT: &str = "menu.bookmark_layout";
#[cfg(feature = "bookmarks")]
pub(crate) const BOOKMARK_PANEL_LAYOUT: &str = "menu.bookmark_panel_layout";
#[cfg(all(feature = "bookmarks", feature = "containers"))]
pub(crate) const BOOKMARK_DEFAULT: &str = r#"[{"name":"Open in","items":["open_window","open_private","-","open_panel","new_panel","-","open_container"]},{"name":"Sort","items":["name_asc","name_desc","url_asc","url_desc","time_asc","time_desc"]},"-","create_bookmark","create_folder","create_separator","-","as_bookmarks","as_tabs","collapse","-","copy_urls","copy_titles","move","edit","delete","edit_layout"]"#;
#[cfg(all(feature = "bookmarks", not(feature = "containers")))]
pub(crate) const BOOKMARK_DEFAULT: &str = r#"[{"name":"Open in","items":["open_window","open_private","-","open_panel","new_panel","-"]},{"name":"Sort","items":["name_asc","name_desc","url_asc","url_desc","time_asc","time_desc"]},"-","create_bookmark","create_folder","create_separator","-","as_bookmarks","as_tabs","collapse","-","copy_urls","copy_titles","move","edit","delete","edit_layout"]"#;
#[cfg(feature = "bookmarks")]
pub(crate) const BOOKMARK_PANEL_DEFAULT: &str = r#"["collapse","switch_view","convert_tabs","choose_root","all_folders","auto_convert","-","unload","settings","hide","remove","edit_layout"]"#;
#[cfg(feature = "bookmarks")]
const BOOKMARK_ACTIONS: &[&str] = &[
    "new_tab",
    "open_panel",
    "open_window",
    "open_private",
    "new_panel",
    #[cfg(feature = "containers")]
    "open_container",
    "name_asc",
    "name_desc",
    "url_asc",
    "url_desc",
    "time_asc",
    "time_desc",
    "create_bookmark",
    "create_folder",
    "create_separator",
    "as_bookmarks",
    "as_tabs",
    "collapse",
    "copy_urls",
    "copy_titles",
    "move",
    "edit",
    "delete",
    "copy_templates",
    "paste",
    "edit_layout",
];
#[cfg(feature = "bookmarks")]
const BOOKMARK_PANEL_ACTIONS: &[&str] = &[
    "collapse",
    "switch_view",
    "convert_tabs",
    "choose_root",
    "all_folders",
    "auto_convert",
    "unload",
    "settings",
    "sidebar_settings",
    "hide",
    "remove",
    "paste",
    "edit_layout",
];

#[cfg(feature = "panels")]
const TAB_DEFAULT: &str = r#"["tools","move","reopen","reopen_engine","sort_all","-","pin","duplicate","keep_loaded","unload","copy_urls","edit_title","-","site_settings","close","edit_layout"]"#;
#[cfg(not(feature = "panels"))]
const TAB_DEFAULT: &str = r#"["tools","move","reopen","reopen_engine","sort_all","-","pin","duplicate","keep_loaded","unload","copy_urls","edit_title","-","close","edit_layout"]"#;
#[cfg(feature = "bookmarks")]
#[cfg(feature = "panels")]
const PANEL_DEFAULT: &str = r#"["tools","sort","-","select_all","collapse","dedupe","close","-","save_bookmarks","restore_bookmarks","convert_bookmarks","-","settings","hide","remove_panel","-","link_bookmarks","unlink_bookmarks","new_panel","edit_layout"]"#;
#[cfg(not(feature = "bookmarks"))]
#[cfg(feature = "panels")]
const PANEL_DEFAULT: &str = r#"["tools","sort","-","select_all","collapse","dedupe","close","-","settings","hide","remove_panel","-","new_panel","edit_layout"]"#;
const TAB_ACTIONS: &[&str] = &[
    "tools",
    "undo",
    "mute",
    "reload",
    "unload",
    "edit_layout",
    "paste",
    "move",
    "reopen",
    "reopen_engine",
    #[cfg(feature = "containers")]
    "open_copy",
    "copy_in_window",
    #[cfg(feature = "panels")]
    "site_settings",
    "color",
    "sort",
    "sort_tree",
    "sort_all",
    "pin",
    "duplicate",
    "keep_loaded",
    "copy_urls",
    "copy_titles",
    "copy_templates",
    "edit_title",
    "group",
    "flatten",
    #[cfg(feature = "bookmarks")]
    "bookmark",
    "close",
    "unload_others",
    "dedupe",
    "clear_site_data",
    "close_descendants",
    "close_branch",
    "close_above",
    "close_below",
    "close_others",
];
#[cfg(feature = "panels")]
const PANEL_ACTIONS: &[&str] = &[
    "tools",
    "undo",
    "mute",
    "reload",
    "unload",
    "edit_layout",
    "paste",
    "sort",
    "select_all",
    "collapse",
    "dedupe",
    "close",
    "hide",
    "settings",
    "sidebar_settings",
    #[cfg(feature = "bookmarks")]
    "save_bookmarks",
    #[cfg(feature = "bookmarks")]
    "restore_bookmarks",
    #[cfg(feature = "bookmarks")]
    "convert_bookmarks",
    #[cfg(feature = "bookmarks")]
    "link_bookmarks",
    #[cfg(feature = "bookmarks")]
    "unlink_bookmarks",
    "new_panel",
    "remove_panel",
];
const MAX_SUBMENU_DEPTH: usize = 4;

pub(super) static ENTRIES: &[PrefEntry] = &[
    boolean(
        "menu.show_disabled",
        true,
        "Show unavailable context menu actions.",
    ),
    boolean(
        "menu.show_icons",
        true,
        "Show icons and color swatches in context menus.",
    ),
    #[cfg(feature = "containers")]
    text(
        IGNORE_CONTAINERS,
        "",
        "Hide named containers in context menus: comma-separated names or /regex/ patterns.",
    ),
    text(
        TAB_LAYOUT,
        TAB_DEFAULT,
        "Tab menu: reorder IDs, use '-' for a divider, or add {\"name\":\"More\",\"items\":[\"paste\"]}. Optional IDs include color, group, flatten, copy_titles, open_copy, copy_in_window, copy_templates, paste, clear_site_data, unload_others, dedupe, close_descendants, close_branch, close_above, close_below, and close_others. Reset restores defaults.",
    ),
    #[cfg(feature = "panels")]
    text(
        PANEL_LAYOUT,
        PANEL_DEFAULT,
        "Tab-panel menu: reorder IDs, use '-' for a divider, or add {\"name\":\"More\",\"items\":[\"paste\"]}. Optional ID: paste. Reset restores defaults.",
    ),
    #[cfg(feature = "bookmarks")]
    text(
        BOOKMARK_LAYOUT,
        BOOKMARK_DEFAULT,
        "Bookmark context menu layout.",
    ),
    #[cfg(feature = "bookmarks")]
    text(
        BOOKMARK_PANEL_LAYOUT,
        BOOKMARK_PANEL_DEFAULT,
        "Bookmark-panel context menu layout.",
    ),
];

#[derive(Clone, Deserialize, Serialize)]
#[serde(untagged, deny_unknown_fields)]
pub(crate) enum LayoutEntry {
    Action(String),
    Submenu {
        name: String,
        items: Vec<LayoutEntry>,
    },
}

pub(crate) struct MenuLayoutKind {
    pub label: &'static str,
    pub actions: &'static [&'static str],
    pub default: &'static str,
}

pub(crate) fn menu_layout_kind(pref: &str) -> Option<MenuLayoutKind> {
    match pref {
        TAB_LAYOUT => Some(MenuLayoutKind {
            label: "Tab menu",
            actions: TAB_ACTIONS,
            default: TAB_DEFAULT,
        }),
        #[cfg(feature = "panels")]
        PANEL_LAYOUT => Some(MenuLayoutKind {
            label: "Tabs panel menu",
            actions: PANEL_ACTIONS,
            default: PANEL_DEFAULT,
        }),
        #[cfg(feature = "bookmarks")]
        BOOKMARK_LAYOUT => Some(MenuLayoutKind {
            label: "Bookmark menu",
            actions: BOOKMARK_ACTIONS,
            default: BOOKMARK_DEFAULT,
        }),
        #[cfg(feature = "bookmarks")]
        BOOKMARK_PANEL_LAYOUT => Some(MenuLayoutKind {
            label: "Bookmarks panel menu",
            actions: BOOKMARK_PANEL_ACTIONS,
            default: BOOKMARK_PANEL_DEFAULT,
        }),
        _ => None,
    }
}

pub(crate) fn read_layout(pref: &str, input: &str) -> Result<Vec<LayoutEntry>, String> {
    let kind = menu_layout_kind(pref).ok_or_else(|| format!("Unknown menu layout: {pref}"))?;
    let entries = serde_json::from_str::<Vec<LayoutEntry>>(input)
        .map_err(|error| format!("Invalid menu layout: {error}"))?;
    validate_entries(&entries, kind.actions, &mut HashSet::new(), 0)?;
    Ok(entries)
}

fn validate_entries<'a>(
    entries: &'a [LayoutEntry],
    actions: &[&str],
    seen: &mut HashSet<&'a str>,
    depth: usize,
) -> Result<(), String> {
    if depth > MAX_SUBMENU_DEPTH {
        return Err(format!("Use at most {MAX_SUBMENU_DEPTH} nested menus."));
    }
    for entry in entries {
        match entry {
            LayoutEntry::Action(key) => validate_action(key, actions, seen, depth)?,
            LayoutEntry::Submenu { name, items } => {
                if name.trim().is_empty() {
                    return Err("Enter a submenu name.".into());
                }
                validate_entries(items, actions, seen, depth + 1)?;
            }
        }
    }
    Ok(())
}

fn validate_action<'a>(
    key: &'a str,
    actions: &[&str],
    seen: &mut HashSet<&'a str>,
    depth: usize,
) -> Result<(), String> {
    if key == "-" {
        return Ok(());
    }
    if !actions.contains(&key) {
        return Err(format!("Unknown menu action: {key}"));
    }
    if key == "tools" && depth > 0 {
        return Err("Keep 'tools' at the top menu level, or use individual tool IDs.".into());
    }
    if !seen.insert(key) {
        return Err(format!("Menu action appears twice: {key}"));
    }
    Ok(())
}

#[cfg(feature = "containers")]
pub(crate) enum ContainerRule {
    Name(String),
    Pattern(Regex),
}

#[cfg(feature = "containers")]
impl ContainerRule {
    pub(crate) fn matches(&self, name: &str) -> bool {
        match self {
            Self::Name(text) => text == name,
            Self::Pattern(pattern) => pattern.is_match(name),
        }
    }
}

#[cfg(feature = "containers")]
pub(crate) fn parse_container_rules(input: &str) -> Result<Vec<ContainerRule>, regex::Error> {
    input
        .split(',')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(|part| {
            match part
                .strip_prefix('/')
                .and_then(|part| part.strip_suffix('/'))
            {
                Some(pattern) => Regex::new(pattern).map(ContainerRule::Pattern),
                None => Ok(ContainerRule::Name(part.to_owned())),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "bookmarks")]
    use super::{BOOKMARK_DEFAULT, BOOKMARK_LAYOUT, BOOKMARK_PANEL_DEFAULT, BOOKMARK_PANEL_LAYOUT};
    #[cfg(feature = "containers")]
    use super::{IGNORE_CONTAINERS, parse_container_rules};
    #[cfg(feature = "panels")]
    use super::{PANEL_DEFAULT, PANEL_LAYOUT};
    use super::{TAB_DEFAULT, TAB_LAYOUT, read_layout};
    use crate::prefs::{PrefValue, Prefs};

    #[test]
    fn every_menu_layout_preference_accepts_its_default_and_rejects_unknown_actions() {
        let layouts = [
            (TAB_LAYOUT, TAB_DEFAULT),
            #[cfg(feature = "panels")]
            (PANEL_LAYOUT, PANEL_DEFAULT),
            #[cfg(feature = "bookmarks")]
            (BOOKMARK_LAYOUT, BOOKMARK_DEFAULT),
            #[cfg(feature = "bookmarks")]
            (BOOKMARK_PANEL_LAYOUT, BOOKMARK_PANEL_DEFAULT),
        ];
        for (pref, default) in layouts {
            assert!(read_layout(pref, default).is_ok(), "{pref}");
            assert!(
                read_layout(pref, r#"["no_such_action"]"#).is_err(),
                "{pref}"
            );
        }
    }

    #[test]
    fn layout_validation_checks_menu_actions_across_submenus() {
        assert!(read_layout(TAB_LAYOUT, TAB_DEFAULT).is_ok());
        #[cfg(feature = "panels")]
        assert!(read_layout(PANEL_LAYOUT, PANEL_DEFAULT).is_ok());
        assert!(
            read_layout(
                TAB_LAYOUT,
                r#"["pin",{"name":"Work","items":["copy_templates","-"]}]"#
            )
            .is_ok()
        );
        assert!(read_layout(TAB_LAYOUT, r#"["pin",{"name":"Work","items":["pin"]}]"#).is_err());
        // A blank submenu name and a nested "tools" group are rejected.
        assert!(read_layout(TAB_LAYOUT, r#"[{"name":"  ","items":["pin"]}]"#).is_err());
        assert!(read_layout(TAB_LAYOUT, r#"[{"name":"More","items":["tools"]}]"#).is_err());
        #[cfg(feature = "panels")]
        assert!(read_layout(PANEL_LAYOUT, r#"["pin"]"#).is_err());
    }

    #[cfg(not(any(feature = "panels", feature = "bookmarks", feature = "containers")))]
    #[test]
    fn flat_menu_editor_rejects_actions_for_omitted_features() {
        assert!(super::menu_layout_kind("menu.tab_panel_layout").is_none());
        for action in ["bookmark", "site_settings", "open_copy"] {
            let value = format!(r#"["{action}"]"#);
            assert!(read_layout(TAB_LAYOUT, &value).is_err(), "{action}");
        }
    }

    #[test]
    fn a_rejected_submenu_edit_preserves_the_saved_layout() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("prefs.toml");
        let mut prefs = Prefs::load(&path).unwrap();
        let layout = r#"["pin",{"name":"Work","items":["reopen","-"]},"close"]"#;
        prefs
            .set(TAB_LAYOUT, PrefValue::Str(layout.into()))
            .unwrap();

        let duplicate = r#"["pin",{"name":"Work","items":["reopen","pin"]},"close"]"#;
        let error = prefs
            .set(TAB_LAYOUT, PrefValue::Str(duplicate.into()))
            .unwrap_err();
        assert_eq!(error, "Menu action appears twice: pin");
        assert_eq!(prefs.str(TAB_LAYOUT), layout);
        assert_eq!(Prefs::load(&path).unwrap().str(TAB_LAYOUT), layout);
    }

    #[test]
    fn menu_layout_saves_four_submenu_levels_but_rejects_five() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("prefs.toml");
        let mut prefs = Prefs::load(&path).unwrap();
        let four_levels = r#"[{"name":"One","items":[
            {"name":"Two","items":[
                {"name":"Three","items":[
                    {"name":"Four","items":["pin"]}
                ]}
            ]}
        ]}]"#;
        prefs
            .set(TAB_LAYOUT, PrefValue::Str(four_levels.into()))
            .unwrap();
        assert_eq!(Prefs::load(&path).unwrap().str(TAB_LAYOUT), four_levels);

        let five_levels = r#"[{"name":"One","items":[
            {"name":"Two","items":[
                {"name":"Three","items":[
                    {"name":"Four","items":[
                        {"name":"Five","items":["pin"]}
                    ]}
                ]}
            ]}
        ]}]"#;
        let error = prefs
            .set(TAB_LAYOUT, PrefValue::Str(five_levels.into()))
            .unwrap_err();
        assert_eq!(error, "Use at most 4 nested menus.");
        assert_eq!(prefs.str(TAB_LAYOUT), four_levels);
        assert_eq!(Prefs::load(&path).unwrap().str(TAB_LAYOUT), four_levels);
    }

    #[cfg(feature = "panels")]
    #[test]
    fn invalid_stored_menu_does_not_discard_valid_layouts_or_rewrite_the_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("prefs.toml");
        let invalid = r#"["pin",{"name":"Work","items":["pin"]}]"#;
        let valid = r#"["hide","-","settings","remove_panel"]"#;
        let mut table = toml::Table::new();
        table.insert(TAB_LAYOUT.into(), toml::Value::String(invalid.into()));
        table.insert(PANEL_LAYOUT.into(), toml::Value::String(valid.into()));
        let contents = toml::to_string(&table).unwrap();
        std::fs::write(&path, &contents).unwrap();

        let mut prefs = Prefs::load(&path).unwrap();
        assert_eq!(prefs.str(TAB_LAYOUT), TAB_DEFAULT);
        assert!(!prefs.is_modified(TAB_LAYOUT));
        assert_eq!(prefs.str(PANEL_LAYOUT), valid);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), contents);

        let repaired = r#"["pin","close"]"#;
        prefs
            .set(TAB_LAYOUT, PrefValue::Str(repaired.into()))
            .unwrap();
        let reopened = Prefs::load(&path).unwrap();
        assert_eq!(reopened.str(TAB_LAYOUT), repaired);
        assert_eq!(reopened.str(PANEL_LAYOUT), valid);
    }

    #[test]
    fn stored_menu_layouts_keep_their_order_until_reset() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("prefs.toml");
        let custom = [
            (
                TAB_LAYOUT,
                r#"["close","reopen","color","copy_titles"]"#,
                TAB_DEFAULT,
            ),
            #[cfg(feature = "panels")]
            (
                PANEL_LAYOUT,
                r#"["hide","-","settings","remove_panel"]"#,
                PANEL_DEFAULT,
            ),
            #[cfg(feature = "bookmarks")]
            (
                BOOKMARK_LAYOUT,
                r#"[{"name":"Open in","items":["new_tab","open_panel","open_window","open_private","new_panel","open_container"]}]"#,
                BOOKMARK_DEFAULT,
            ),
        ];
        let mut prefs = Prefs::load(&path).unwrap();
        for (key, value, _) in custom {
            prefs.set(key, PrefValue::Str(value.into())).unwrap();
        }
        let mut prefs = Prefs::load(&path).unwrap();
        for (key, value, _) in custom {
            assert_eq!(prefs.str(key), value);
            prefs.reset(key).unwrap();
        }
        let prefs = Prefs::load(&path).unwrap();
        for (key, _, default) in custom {
            assert_eq!(prefs.str(key), default);
        }
    }

    #[cfg(feature = "containers")]
    #[test]
    fn an_invalid_ignored_container_pattern_is_rejected_when_set_or_loaded() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("prefs.toml");
        let mut prefs = Prefs::load(&path).unwrap();
        let valid = "Work, /^Test/";
        prefs
            .set(IGNORE_CONTAINERS, PrefValue::Str(valid.into()))
            .unwrap();
        let error = prefs
            .set(IGNORE_CONTAINERS, PrefValue::Str("Work, /[bad/".into()))
            .unwrap_err();
        assert!(error.contains("unclosed character class"), "{error}");
        assert_eq!(prefs.str(IGNORE_CONTAINERS), valid);
        // Only the container rule is parsed as a pattern list.
        prefs
            .set(
                "omnibox.switch_to_panel_prefix",
                PrefValue::Str("/[bad/".into()),
            )
            .unwrap();
        assert_eq!(Prefs::load(&path).unwrap().str(IGNORE_CONTAINERS), valid);

        let mut table = toml::Table::new();
        table.insert(IGNORE_CONTAINERS.into(), "/[bad/".into());
        std::fs::write(&path, toml::to_string(&table).unwrap()).unwrap();
        let loaded = Prefs::load(&path).unwrap();
        assert_eq!(loaded.str(IGNORE_CONTAINERS), "");
        assert!(!loaded.is_modified(IGNORE_CONTAINERS));
    }

    #[cfg(feature = "containers")]
    #[test]
    fn container_names_match_exactly_unless_the_rule_is_a_pattern() {
        let rules = parse_container_rules("Work, /^Test [0-9]+$/").unwrap();
        assert!(rules.iter().any(|rule| rule.matches("Work")));
        assert!(rules.iter().any(|rule| rule.matches("Test 2")));
        assert!(!rules.iter().any(|rule| rule.matches("Not Work")));
        assert!(parse_container_rules("/[bad/").is_err());
        // Only a rule wrapped in slashes is a pattern.
        let literal = parse_container_rules("/work").unwrap();
        assert!(literal.iter().any(|rule| rule.matches("/work")));
        assert!(!literal.iter().any(|rule| rule.matches("network")));
        // Stray separators add no rule, so a nameless container stays visible.
        let spaced = parse_container_rules(" Work ,, ").unwrap();
        assert_eq!(spaced.len(), 1);
        assert!(!spaced.iter().any(|rule| rule.matches("")));
    }
}
