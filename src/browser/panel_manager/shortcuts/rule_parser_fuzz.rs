use super::{format_shortcut, parse_shortcuts};
use crate::containers::{Container, Containers};
use crate::panel_layout::NewTabButton;
use crate::rule_parser_fuzz::{Rng, cases};

fn raw_input(seed: u64, rng: &mut Rng, work: &str) -> (String, Option<bool>) {
    match seed {
        0 => return (String::new(), Some(true)),
        1 => return (" \t\n\u{2003}".into(), Some(true)),
        3 => {
            return (
                format!("https://example.org/{}", "界".repeat(8192)),
                Some(true),
            );
        }
        4 => return ("界".repeat(8192), Some(false)),
        _ => (),
    }
    match seed % 5 {
        0 => native(rng, work),
        1 => named(rng),
        2 => malformed_json(seed / 5, rng),
        3 => (
            rng.fragments(
                &[
                    "https://", "容器", "@", ",", " ", "\t", "[", "]", "|", "\0", "file:",
                    "http://[",
                ],
                "",
            ),
            None,
        ),
        _ => (
            rng.pick(&[
                "no-such-container",
                "container:unknown",
                "container:@not-a-url",
                "example.org",
            ])
            .into(),
            Some(false),
        ),
    }
}

fn native(rng: &mut Rng, work: &str) -> (String, Option<bool>) {
    let container = format!("container:{work}");
    let combined = format!("container:{work}@https://例.example/🦀");
    (
        rng.fragments(
            &[
                "|",
                "container:",
                &container,
                &combined,
                "https://example.org/a",
                "about:blank",
                "https://例.example/🦀",
            ],
            " \t",
        ),
        Some(true),
    )
}

fn named(rng: &mut Rng) -> (String, Option<bool>) {
    let entries: Vec<_> = (0..rng.below(6))
        .map(|_| {
            rng.pick(&[
                "",
                "Work Profile",
                "firefox-default",
                "https://example.org/",
                "https://例.example/🦀,Work Profile",
                "https://e/a b",
                "container:",
            ])
        })
        .collect();
    (serde_json::to_string(&entries).unwrap(), Some(true))
}

fn malformed_json(seed: u64, rng: &mut Rng) -> (String, Option<bool>) {
    let text = match seed {
        0 => format!("{}0{}", "[".repeat(512), "]".repeat(512)),
        1 => format!("[\"{}", "界".repeat(16_384)),
        _ => rng
            .pick(&[
                "[",
                "[null]",
                "[1]",
                "[{}]",
                "[\"Work Profile\",]",
                "[\"\u{0000}\"]",
                "[\"unknown name\"]",
                "[\"\"",
                "[[\"\"]]",
            ])
            .into(),
    };
    (text, Some(false))
}

// A URL with the `container` scheme has no native spelling: `container:` names
// the default container. Such a URL cannot load a page, so the editor keeps it ambiguous.
fn native_roundtrippable(button: &NewTabButton) -> bool {
    button.container.is_some()
        || !button
            .url
            .as_deref()
            .is_some_and(|url| url.starts_with("container:"))
}

/// Compares shortcuts by the page they open, since the editor writes a URL
/// containing whitespace in its parsed form.
fn load_targets(buttons: &[NewTabButton]) -> Vec<(Option<String>, Option<String>)> {
    buttons
        .iter()
        .map(|button| {
            let url = button
                .url
                .as_deref()
                .map(|url| url::Url::parse(url).map_or_else(|_| url.to_owned(), String::from));
            (button.container.clone(), url)
        })
        .collect()
}

#[test]
fn sidebery_url_with_space_keeps_its_page_in_native_format() {
    let containers = Containers::default();
    let buttons = parse_shortcuts(
        r#"["https://e/a b", "https://e/c d,firefox-default"]"#,
        &containers,
    )
    .unwrap();
    assert_eq!(buttons[0].url.as_deref(), Some("https://e/a b"));
    let rendered: Vec<_> = buttons.iter().map(format_shortcut).collect();
    assert_eq!(rendered, ["https://e/a%20b", "container:@https://e/c%20d"]);
    let reparsed = parse_shortcuts(&rendered.join(" "), &containers).unwrap();
    assert_eq!(reparsed[0].url.as_deref(), Some("https://e/a%20b"));
    assert_eq!(reparsed[1].container.as_deref(), Some(""));
    assert_eq!(reparsed[1].url.as_deref(), Some("https://e/c%20d"));
    assert_eq!(load_targets(&reparsed), load_targets(&buttons));
}

#[test]
fn parses_and_round_trips_panel_shortcuts() {
    let mut containers = Containers::default();
    let work = containers
        .edit(Container {
            name: "Work Profile".into(),
            ..Container::draft()
        })
        .unwrap();
    cases(|seed, rng| {
        let (text, expected) = raw_input(seed, rng, &work);
        let result = parse_shortcuts(&text, &containers);
        if let Some(accepted) = expected {
            assert_eq!(
                result.is_ok(),
                accepted,
                "input: {text:?}, result: {result:?}"
            );
        }
        if let Ok(buttons) = result
            && buttons.iter().all(native_roundtrippable)
        {
            let rendered = buttons
                .iter()
                .map(format_shortcut)
                .collect::<Vec<_>>()
                .join(" ");
            let reparsed = parse_shortcuts(&rendered, &containers)
                .unwrap_or_else(|error| panic!("rendered: {rendered:?}: {error}"));
            assert_eq!(
                load_targets(&reparsed),
                load_targets(&buttons),
                "input: {text:?}, rendered: {rendered:?}"
            );
        }
    });
}
