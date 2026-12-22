//! The user's changed shortcuts, saved as `"shortcuts.<id>"` beside the other preferences.

use std::collections::BTreeMap;

use gpui_widgets::shortcuts::Changes;

pub(super) const PREFIX: &str = "shortcuts.";

/// The keys saved for one action: a string for one key, empty for none, or a list.
pub(super) fn read_keys(value: &toml::Value) -> Result<Vec<String>, String> {
    let keys = match value {
        toml::Value::String(key) => vec![key.as_str()],
        toml::Value::Array(keys) => keys
            .iter()
            .map(|key| key.as_str().ok_or("Each shortcut must be text."))
            .collect::<Result<_, _>>()?,
        _ => return Err("A shortcut must be text or a list of texts.".into()),
    };
    Ok(keys
        .into_iter()
        .filter(|key| !key.trim().is_empty())
        .map(canonical_key)
        .collect())
}

pub(super) fn write_keys(changes: &Changes) -> BTreeMap<String, toml::Value> {
    changes
        .iter()
        .map(|(id, keys)| {
            let value = match keys.as_slice() {
                [] => toml::Value::String(String::new()),
                [key] => toml::Value::String(key.clone()),
                keys => toml::Value::from(keys.to_vec()),
            };
            (format!("{PREFIX}{id}"), value)
        })
        .collect()
}

/// Rewrites a hand-written key such as `Alt+Shift+Period` the way GPUI names it.
fn canonical_key(text: &str) -> String {
    text.split_whitespace()
        .map(canonical_step)
        .collect::<Vec<_>>()
        .join(" ")
}

fn canonical_step(step: &str) -> String {
    let step = step.to_ascii_lowercase();
    let at = step
        .char_indices()
        .rev()
        // The last character is a key even when it is a separator: "Ctrl++".
        .skip(1)
        .find(|(_, character)| matches!(character, '+' | '-'))
        .map_or(0, |(index, _)| index + 1);
    let (modifiers, key) = step.split_at(at);
    let key = match key {
        "period" => ".",
        "comma" => ",",
        "return" => "enter",
        key => key,
    };
    format!("{}{key}", modifiers.replace('+', "-"))
}

#[cfg(test)]
mod tests {
    use super::{canonical_key, read_keys, write_keys};

    #[test]
    fn hand_written_keys_get_gpui_names() {
        for (text, key) in [
            ("  Alt+Shift+K ", "alt-shift-k"),
            ("Alt+Period", "alt-."),
            ("alt-comma", "alt-,"),
            ("Alt+Return", "alt-enter"),
            ("Ctrl++", "ctrl-+"),
            ("ctrl--", "ctrl--"),
            ("ctrl-+", "ctrl-+"),
            ("F6", "f6"),
            ("Alt+G  I", "alt-g i"),
        ] {
            assert_eq!(canonical_key(text), key, "{text}");
            assert_eq!(canonical_key(key), key, "{key}");
        }
    }

    #[test]
    fn no_key_one_key_and_several_keys_survive_a_round_trip() {
        let changes = [
            ("fold_branch", vec![]),
            ("new_tab", vec!["alt-t"]),
            ("reload", vec!["f6", "ctrl-r"]),
        ]
        .map(|(id, keys)| (id.to_owned(), keys.into_iter().map(str::to_owned).collect()))
        .into();
        let saved = write_keys(&changes);
        assert_eq!(saved["shortcuts.fold_branch"].as_str(), Some(""));
        assert_eq!(saved["shortcuts.new_tab"].as_str(), Some("alt-t"));
        for (id, keys) in &changes {
            assert_eq!(
                &read_keys(&saved[&format!("shortcuts.{id}")]).unwrap(),
                keys
            );
        }
        assert!(read_keys(&toml::Value::Integer(3)).is_err());
        assert!(read_keys(&toml::Value::Array(vec![toml::Value::Boolean(true)])).is_err());
    }
}
