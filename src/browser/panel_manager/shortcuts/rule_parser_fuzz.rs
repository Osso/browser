use super::{format_shortcut, parse_shortcuts};
use crate::containers::{Container, Containers};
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
        if let Ok(buttons) = result {
            let rendered = buttons
                .iter()
                .map(format_shortcut)
                .collect::<Vec<_>>()
                .join(" ");
            assert_eq!(
                parse_shortcuts(&rendered, &containers),
                Ok(buttons),
                "input: {text:?}, rendered: {rendered:?}"
            );
        }
    });
}
