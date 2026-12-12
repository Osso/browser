use super::{PrefEntry, PrefKind, PrefValueRef};

macro_rules! shortcuts {
    ($( $(#[$attr:meta])* ($id:literal, $default:literal, $label:literal)),* $(,)?) => {
        pub(super) static ENTRIES: &[PrefEntry] = &[$($( #[$attr])* PrefEntry {
            name: concat!("shortcuts.", $id),
            kind: PrefKind::Shortcut,
            default: PrefValueRef::Str($default),
            description: $label,
        }),*];
    };
}

shortcuts! {
    ("_execute_sidebar_action", "ctrl-e", "Toggle the sidebar"),
    #[cfg(feature = "panels")]
    ("loop_panels_forwards", "", "Loop panels forwards"),
    #[cfg(feature = "panels")]
    ("loop_panels_backwards", "", "Loop panels backwards"),
    #[cfg(feature = "panels")]
    ("next_panel", "alt-.", "Next panel"),
    #[cfg(feature = "panels")]
    ("prev_panel", "alt-,", "Prev panel"),
#[cfg(feature = "panels")]
    ("new_tab_on_panel", "ctrl-space", "New tab on panel"),
    ("new_tab_in_group", "ctrl-shift-space", "New tab in group"),
    ("new_tab_as_first_child", "", "New tab as first child"),
    ("new_tab_as_last_child", "", "New tab as last child"),
    ("fold_branch", "", "Fold branch"),
    ("expand_branch", "", "Expand branch"),
    ("toggle_branch", "", "Toggle branch"),
    ("fold_inact_branches", "", "Fold inact branches"),
    ("activate_prev_active_tab", "", "Activate prev active tab"),
    ("activate_next_active_tab", "", "Activate next active tab"),
#[cfg(feature = "panels")]
    ("activate_panel_prev_active_tab", "", "Activate panel prev active tab"),
#[cfg(feature = "panels")]
    ("activate_panel_next_active_tab", "", "Activate panel next active tab"),
    ("activate_prev_active_tab_c", "", "Activate prev active tab c"),
    ("move_tabs_up", "", "Move tabs up"),
    ("move_tabs_down", "", "Move tabs down"),
    ("tabs_indent", "", "Tabs indent"),
    ("tabs_outdent", "", "Tabs outdent"),
    #[cfg(feature = "panels")]
    ("switch_to_panel_0", "", "Switch to panel 0"),
    #[cfg(feature = "panels")]
    ("switch_to_panel_1", "", "Switch to panel 1"),
    #[cfg(feature = "panels")]
    ("switch_to_panel_2", "", "Switch to panel 2"),
    #[cfg(feature = "panels")]
    ("switch_to_panel_3", "", "Switch to panel 3"),
    #[cfg(feature = "panels")]
    ("switch_to_panel_4", "", "Switch to panel 4"),
    #[cfg(feature = "panels")]
    ("switch_to_panel_5", "", "Switch to panel 5"),
    #[cfg(feature = "panels")]
    ("switch_to_panel_6", "", "Switch to panel 6"),
    #[cfg(feature = "panels")]
    ("switch_to_panel_7", "", "Switch to panel 7"),
    #[cfg(feature = "panels")]
    ("switch_to_panel_8", "", "Switch to panel 8"),
    #[cfg(feature = "panels")]
    ("switch_to_panel_9", "", "Switch to panel 9"),
    #[cfg(feature = "panels")]
    ("switch_to_prev_panel", "", "Switch to prev panel"),
    #[cfg(feature = "panels")]
    ("move_tabs_to_panel_0", "", "Move tabs to panel 0"),
    #[cfg(feature = "panels")]
    ("move_tabs_to_panel_1", "", "Move tabs to panel 1"),
    #[cfg(feature = "panels")]
    ("move_tabs_to_panel_2", "", "Move tabs to panel 2"),
    #[cfg(feature = "panels")]
    ("move_tabs_to_panel_3", "", "Move tabs to panel 3"),
    #[cfg(feature = "panels")]
    ("move_tabs_to_panel_4", "", "Move tabs to panel 4"),
    #[cfg(feature = "panels")]
    ("move_tabs_to_panel_5", "", "Move tabs to panel 5"),
    #[cfg(feature = "panels")]
    ("move_tabs_to_panel_6", "", "Move tabs to panel 6"),
    #[cfg(feature = "panels")]
    ("move_tabs_to_panel_7", "", "Move tabs to panel 7"),
    #[cfg(feature = "panels")]
    ("move_tabs_to_panel_8", "", "Move tabs to panel 8"),
    #[cfg(feature = "panels")]
    ("move_tabs_to_panel_9", "", "Move tabs to panel 9"),
    #[cfg(feature = "panels")]
    ("move_tabs_to_panel_start", "", "Move tabs to panel start"),
    #[cfg(feature = "panels")]
    ("move_tabs_to_panel_end", "", "Move tabs to panel end"),
    ("switch_to_parent_tab", "", "Switch to parent tab"),
    ("switch_to_unpinned_tab_0", "", "Switch to unpinned tab 0"),
    ("switch_to_unpinned_tab_1", "", "Switch to unpinned tab 1"),
    ("switch_to_unpinned_tab_2", "", "Switch to unpinned tab 2"),
    ("switch_to_unpinned_tab_3", "", "Switch to unpinned tab 3"),
    ("switch_to_unpinned_tab_4", "", "Switch to unpinned tab 4"),
    ("switch_to_unpinned_tab_5", "", "Switch to unpinned tab 5"),
    ("switch_to_unpinned_tab_6", "", "Switch to unpinned tab 6"),
    ("switch_to_unpinned_tab_7", "", "Switch to unpinned tab 7"),
    ("switch_to_unpinned_tab_8", "", "Switch to unpinned tab 8"),
    ("switch_to_unpinned_tab_9", "", "Switch to unpinned tab 9"),
#[cfg(feature = "panels")]
    ("scroll_to_active_panel_top", "", "Scroll to active panel top"),
#[cfg(feature = "panels")]
    ("scroll_to_active_panel_bottom", "", "Scroll to active panel bottom"),
    ("duplicate_tabs", "", "Duplicate tabs"),
    ("pin_tabs", "", "Pin tabs"),
    #[cfg(feature = "panels")]
    ("hide_act_panel", "", "Hide act panel"),
#[cfg(feature = "panels")]
    ("sort_panel_tabs_by_title_asc", "", "Sort panel tabs by title asc"),
#[cfg(feature = "panels")]
    ("sort_panel_tabs_by_title_des", "", "Sort panel tabs by title des"),
#[cfg(feature = "panels")]
    ("sort_panel_tabs_by_url_asc", "", "Sort panel tabs by url asc"),
#[cfg(feature = "panels")]
    ("sort_panel_tabs_by_url_des", "", "Sort panel tabs by url des"),
#[cfg(feature = "panels")]
    ("sort_panel_tabs_by_time_asc", "", "Sort panel tabs by time asc"),
#[cfg(feature = "panels")]
    ("sort_panel_tabs_by_time_des", "", "Sort panel tabs by time des"),
    #[cfg(feature = "panels")]
    ("open_panel_config", "", "Open panel config"),
    #[cfg(feature = "bookmarks")]
    ("open_bookmarks_sub_panel", "", "Open the bookmarks sidebar"),
    ("search", "", "Start sidebar search"),
    ("copy_title", "", "Copy title"),
    ("copy_url", "", "Copy url"),
    ("copy_tmplt_0", "", "Copy tmplt 0"),
    ("copy_tmplt_1", "", "Copy tmplt 1"),
    ("activate", "alt-space", "Activate"),
    ("reset_selection", "alt-r", "Reset selection"),
#[cfg(feature = "panels")]
    ("rm_tab_on_panel", "", "Rm tab on panel"),
#[cfg(feature = "panels")]
    ("rm_tabs_above_in_panel", "", "Rm tabs above in panel"),
#[cfg(feature = "panels")]
    ("rm_tabs_below_in_panel", "", "Rm tabs below in panel"),
#[cfg(feature = "panels")]
    ("rm_tabs_other_in_panel", "", "Rm tabs other in panel"),
    #[cfg(feature = "panels")]
    ("sel_next_panel", "", "Sel next panel"),
    #[cfg(feature = "panels")]
    ("sel_prev_panel", "", "Sel prev panel"),
    ("select_all", "", "Select all"),
    ("up", "alt-up", "Up"),
    ("down", "alt-down", "Down"),
    ("up_shift", "alt-shift-up", "Up shift"),
    ("down_shift", "alt-shift-down", "Down shift"),
    ("sel_tabs_branch", "", "Sel tabs branch"),
    ("sel_child_tabs", "", "Sel child tabs"),
    ("lock_selection", "", "Lock selection"),
    ("menu", "", "Menu"),
    ("unload_tabs", "", "Unload tabs"),
#[cfg(feature = "panels")]
    ("unload_all_tabs_in_panel", "", "Unload all tabs in panel"),
#[cfg(feature = "panels")]
    ("unload_other_tabs_in_panel", "", "Unload other tabs in panel"),
#[cfg(feature = "panels")]
    ("unload_folded_tabs_in_panel", "", "Unload folded tabs in panel"),
#[cfg(feature = "panels")]
    ("unload_all_tabs_in_inact_panels", "", "Unload all tabs in inact panels"),
    ("move_tab_to_active", "", "Move tab to active"),
    ("switch_to_tab_0", "", "Switch to tab 0"),
    ("switch_to_tab_1", "", "Switch to tab 1"),
    ("switch_to_tab_2", "", "Switch to tab 2"),
    ("switch_to_tab_3", "", "Switch to tab 3"),
    ("switch_to_tab_4", "", "Switch to tab 4"),
    ("switch_to_tab_5", "", "Switch to tab 5"),
    ("switch_to_tab_6", "", "Switch to tab 6"),
    ("switch_to_tab_7", "", "Switch to tab 7"),
    ("switch_to_tab_8", "", "Switch to tab 8"),
    ("switch_to_tab_9", "", "Switch to tab 9"),
    ("switch_to_last_tab", "", "Switch to last tab"),
    ("switch_to_next_tab", "", "Switch to next tab"),
    ("switch_to_prev_tab", "", "Switch to prev tab"),
    ("group_tabs", "", "Group tabs"),
    ("group_tabs_act", "", "Group tabs act"),
    ("flatten_tabs", "", "Flatten tabs"),
    ("edit_title", "", "Edit title"),
    ("sort_tabs_by_title_asc", "", "Sort tabs by title asc"),
    ("sort_tabs_by_title_des", "", "Sort tabs by title des"),
    ("sort_tabs_by_url_asc", "", "Sort tabs by url asc"),
    ("sort_tabs_by_url_des", "", "Sort tabs by url des"),
    ("sort_tabs_by_time_asc", "", "Sort tabs by time asc"),
    ("sort_tabs_by_time_des", "", "Sort tabs by time des"),
    ("copy_tmplt_2", "", "Copy tmplt 2"),
    ("copy_tmplt_3", "", "Copy tmplt 3"),
    ("copy_tmplt_4", "", "Copy tmplt 4"),
}

use super::PrefValue;
use gpui_kit::{Keystroke, OperatingSystem};
use std::collections::{BTreeMap, HashMap};

const OS: OperatingSystem = OperatingSystem::Linux;
const RESERVED: &[&str] = &[
    "ctrl-t",
    "ctrl-f",
    "escape",
    "ctrl-l",
    "ctrl-d",
    "alt-left",
    "alt-right",
    "f5",
    "ctrl-r",
    "ctrl-shift-r",
    "ctrl-f5",
    "ctrl-+",
    "ctrl-=",
    "ctrl--",
    "ctrl-a",
    "ctrl-c",
    "ctrl-v",
    "ctrl-x",
    "ctrl-z",
    "ctrl-shift-z",
    "ctrl-w",
    "ctrl-tab",
    "ctrl-shift-tab",
    "ctrl-shift-t",
    "ctrl-1",
    "ctrl-2",
    "ctrl-3",
    "ctrl-4",
    "ctrl-5",
    "ctrl-6",
    "ctrl-7",
    "ctrl-8",
    "ctrl-9",
    "ctrl-pageup",
    "ctrl-pagedown",
    "enter",
    "tab",
];

pub(super) fn normalize_chord(text: &str) -> Result<String, String> {
    let text = text.trim().to_ascii_lowercase().replace('+', "-");
    if text.is_empty() {
        return Ok(text);
    }
    let stroke = Keystroke::parse_with_os(&text, OS).map_err(|error| error.to_string())?;
    if stroke.key_char.is_some() || !valid_key(&stroke.key) {
        return Err("Enter a single shortcut, for example Alt+Shift+K.".into());
    }
    let chord = shortcut_for_event(&stroke);
    let mods = stroke.modifiers;
    let has_shortcut_modifier = mods.control || mods.alt || mods.platform || mods.function;
    if RESERVED.contains(&chord.as_str()) || (!has_shortcut_modifier && !function_key(&stroke.key))
    {
        return Err("Use a shortcut that does not conflict with typing or a browser key.".into());
    }
    Ok(chord)
}

fn function_key(key: &str) -> bool {
    key.strip_prefix('f')
        .and_then(|number| number.parse::<u8>().ok())
        .is_some_and(|number| (1..=24).contains(&number) && key == format!("f{number}"))
}

fn valid_key(key: &str) -> bool {
    (key.len() == 1 && key.as_bytes()[0].is_ascii_graphic())
        || function_key(key)
        || matches!(
            key,
            "period"
                | "comma"
                | "space"
                | "up"
                | "down"
                | "left"
                | "right"
                | "home"
                | "end"
                | "pageup"
                | "pagedown"
                | "enter"
                | "return"
                | "backspace"
                | "delete"
                | "insert"
                | "tab"
                | "escape"
        )
}

pub(crate) fn shortcut_for_event(stroke: &Keystroke) -> String {
    let mut stroke = stroke.clone();
    stroke.key = match stroke.key.as_str() {
        "period" | ">" => ".".into(),
        "comma" | "<" => ",".into(),
        "return" => "enter".into(),
        key => key.to_ascii_lowercase(),
    };
    stroke.unparse(OS)
}

fn effective_binding<'a>(values: &'a BTreeMap<String, PrefValue>, entry: &PrefEntry) -> &'a str {
    if let Some(PrefValue::Str(chord)) = values.get(entry.name) {
        return chord;
    }
    let PrefValueRef::Str(default) = entry.default else {
        unreachable!()
    };
    default
}

pub(super) fn command_for_chord(
    values: &BTreeMap<String, PrefValue>,
    chord: &str,
) -> Option<&'static str> {
    if chord.is_empty() {
        return None;
    }
    ENTRIES
        .iter()
        .find(|entry| effective_binding(values, entry) == chord)
        .and_then(|entry| entry.name.strip_prefix("shortcuts."))
}

fn first_conflict(values: &BTreeMap<String, PrefValue>) -> Option<(&'static str, &'static str)> {
    let mut owners = HashMap::new();
    for entry in ENTRIES {
        let chord = effective_binding(values, entry);
        if chord.is_empty() {
            continue;
        }
        if let Some(first) = owners.insert(chord, entry.name) {
            return Some((first, entry.name));
        }
    }
    None
}

pub(super) fn validate_bindings(values: &BTreeMap<String, PrefValue>) -> Result<(), String> {
    match first_conflict(values) {
        Some((first, second)) => Err(format!("Duplicate shortcut: {first} and {second}.")),
        None => Ok(()),
    }
}

pub(super) fn remove_binding_conflicts(values: &mut BTreeMap<String, PrefValue>) {
    while let Some((first, second)) = first_conflict(values) {
        let name = if values.contains_key(second) {
            second
        } else {
            first
        };
        values
            .remove(name)
            .expect("the default shortcuts do not conflict");
        log::warn!("ignoring conflicting shortcut {name:?}; using default");
    }
}

#[cfg(test)]
mod rule_parser_fuzz;

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use gpui_kit::{Keystroke, Modifiers};

    use super::{command_for_chord, normalize_chord, shortcut_for_event};

    #[test]
    fn chord_normalization_ignores_modifier_order_case_and_outer_whitespace() {
        assert_eq!(normalize_chord("  SHIFT+AlT+K  ").unwrap(), "alt-shift-k");
        assert_eq!(normalize_chord("Alt+Shift+K").unwrap(), "alt-shift-k");
    }

    #[test]
    fn chords_find_their_command_and_an_empty_chord_finds_none() {
        let defaults = BTreeMap::new();
        assert_eq!(
            command_for_chord(&defaults, "alt-r"),
            Some("reset_selection")
        );
        assert_eq!(command_for_chord(&defaults, ""), None);
    }

    #[test]
    fn key_events_map_to_lowercase_chords() {
        let stroke = Keystroke {
            modifiers: Modifiers {
                alt: true,
                ..Modifiers::default()
            },
            key: "K".into(),
            key_char: None,
        };
        assert_eq!(shortcut_for_event(&stroke), "alt-k");
    }

    #[test]
    fn chords_need_a_shortcut_modifier_or_an_unreserved_function_key() {
        for (text, chord) in [
            ("super-k", "super-k"),
            ("fn-k", "fn-k"),
            ("f6", "f6"),
            ("alt-f24", "alt-f24"),
            ("Alt+>", "alt-."),
            ("alt-return", "alt-enter"),
            ("", ""),
        ] {
            assert_eq!(normalize_chord(text).as_deref(), Ok(chord), "{text}");
        }
        for text in [
            "k",
            "shift-k",
            "f5",
            "ctrl-t",
            "alt-f25",
            "alt-f05",
            "alt-\u{7f}",
            "alt-k->x",
        ] {
            assert!(normalize_chord(text).is_err(), "{text}");
        }
    }

    #[test]
    fn every_named_navigation_and_editing_key_is_a_valid_shortcut_key() {
        for key in [
            "space",
            "up",
            "down",
            "left",
            "right",
            "home",
            "end",
            "pageup",
            "pagedown",
            "enter",
            "backspace",
            "delete",
            "insert",
            "tab",
            "escape",
        ] {
            let chord = format!("ctrl-alt-{key}");
            assert_eq!(normalize_chord(&chord).as_deref(), Ok(chord.as_str()));
        }
        // Alt+Left and Alt+Right stay Back and Forward.
        assert!(normalize_chord("alt-left").is_err());
        assert_eq!(normalize_chord("alt-period").as_deref(), Ok("alt-."));
        assert_eq!(normalize_chord("alt-comma").as_deref(), Ok("alt-,"));
        assert!(normalize_chord("alt-capslock").is_err());
    }
}
