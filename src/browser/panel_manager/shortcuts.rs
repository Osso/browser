//! Parse the shortcut editor's native tokens or Sidebery's ordered string list.

use crate::containers::Containers;
use crate::panel_layout::NewTabButton;

pub(super) fn parse_shortcuts(
    text: &str,
    containers: &Containers,
) -> Result<Vec<NewTabButton>, String> {
    let text = text.trim();
    if text.starts_with('[') {
        let entries = serde_json::from_str::<Vec<String>>(text)
            .map_err(|error| format!("Read shortcut list: {error}"))?;
        return entries
            .iter()
            .map(|entry| parse_named_shortcut(entry.trim(), containers))
            .collect();
    }
    text.split_whitespace()
        .map(|entry| parse_shortcut(entry, containers))
        .collect()
}

fn parse_shortcut(text: &str, containers: &Containers) -> Result<NewTabButton, String> {
    let text = text.trim();
    if text.is_empty() || text == "|" {
        return Ok(NewTabButton::default());
    }
    #[cfg(feature = "containers")]
    if let Some(named) = text.strip_prefix("container:") {
        return parse_native_container(named, containers);
    }
    if url::Url::parse(text).is_ok() {
        return Ok(NewTabButton {
            url: Some(text.to_owned()),
            container: None,
        });
    }
    parse_named_shortcut(text, containers)
}

#[cfg(feature = "containers")]
fn parse_native_container(text: &str, containers: &Containers) -> Result<NewTabButton, String> {
    let (id, url) = text
        .split_once('@')
        .map_or((text, None), |(id, url)| (id, Some(url)));
    if !id.is_empty() && containers.find(id).is_none() {
        return Err(format!("Unknown container: {id}"));
    }
    if let Some(url) = url {
        url::Url::parse(url).map_err(|_| format!("Enter a full URL: {url}"))?;
    }
    Ok(NewTabButton {
        url: url.map(str::to_owned),
        container: Some(id.to_owned()),
    })
}

fn parse_named_shortcut(text: &str, containers: &Containers) -> Result<NewTabButton, String> {
    let mut shortcut = NewTabButton::default();
    if text.is_empty() {
        return Ok(shortcut);
    }
    for part in text.split(',').map(str::trim) {
        if url::Url::parse(part).is_ok() {
            shortcut.url = Some(part.to_owned());
        } else if let Some(id) = named_container(part, containers) {
            shortcut.container = Some(id.to_owned());
        } else {
            return Err(format!(
                "Unknown shortcut part {part:?}; use a URL or container name."
            ));
        }
    }
    Ok(shortcut)
}

fn named_container<'a>(name: &str, containers: &'a Containers) -> Option<&'a str> {
    #[cfg(not(feature = "containers"))]
    {
        let _ = (name, containers);
        return None;
    }
    #[cfg(feature = "containers")]
    {
        if name == "firefox-default" {
            return Some("");
        }
        containers
            .entries()
            .iter()
            .find(|entry| entry.name == name)
            .map(|entry| entry.id.as_str())
    }
}

pub(super) fn format_shortcut(button: &NewTabButton) -> String {
    match (&button.container, button.url.as_deref().map(editor_url)) {
        (Some(id), Some(url)) => format!("container:{id}@{url}"),
        (Some(id), None) => format!("container:{id}"),
        (None, Some(url)) => url,
        (None, None) => "|".into(),
    }
}

/// Native tokens are whitespace-separated, so a URL imported with whitespace is
/// written in its parsed form, which encodes the whitespace and loads the same page.
fn editor_url(url: &str) -> String {
    if !url.chars().any(char::is_whitespace) {
        return url.to_owned();
    }
    url::Url::parse(url).map_or_else(|_| url.to_owned(), String::from)
}

#[cfg(all(test, feature = "containers"))]
mod rule_parser_fuzz;

#[cfg(test)]
mod tests {
    use super::{format_shortcut, parse_shortcuts};
    use crate::containers::{Container, Containers};

    #[cfg(feature = "containers")]
    #[test]
    fn reads_named_and_default_containers_and_preserves_the_line_break() {
        let mut containers = Containers::default();
        let work = containers
            .edit(Container {
                name: "Work Profile".into(),
                ..Container::draft()
            })
            .unwrap();
        // Sidebery trims each comma part; a blank entry is a line break.
        let raw = r#"["https://example.org/work, Work Profile", " ", "firefox-default", "https://example.org/news"]"#;
        let buttons = parse_shortcuts(raw, &containers).unwrap();
        assert_eq!(buttons.len(), 4);
        assert_eq!(buttons[0].url.as_deref(), Some("https://example.org/work"));
        assert_eq!(buttons[0].container.as_deref(), Some(work.as_str()));
        assert!(buttons[1].is_separator());
        assert_eq!(buttons[2].container.as_deref(), Some(""));
        let editor = buttons
            .iter()
            .map(format_shortcut)
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(parse_shortcuts(&editor, &containers).unwrap(), buttons);
    }
}
