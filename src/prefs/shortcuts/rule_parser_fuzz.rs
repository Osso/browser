use super::normalize_chord;
use crate::rule_parser_fuzz::{Rng, cases};

fn arbitrary_chord(seed: u64, rng: &mut Rng) -> String {
    match seed {
        0 => String::new(),
        1 => "\t \n\u{2003}".into(),
        2 => "ctrl-".repeat(8192),
        3 => "界".repeat(16384),
        _ => {
            let separator = rng.pick(&["", "+", "-"]);
            rng.fragments(
                &[
                    "ctrl", "alt", "shift", "super", "cmd", "fn", "+", "-", " ", "\t", "F12",
                    "F9999", "é", "🦀", "k", "period", "\0", "enter", "a",
                ],
                separator,
            )
        }
    }
}

fn check_idempotence(text: &str) {
    if let Ok(chord) = normalize_chord(text) {
        assert_eq!(normalize_chord(&chord), Ok(chord), "input: {text:?}");
    }
}

fn check_modifier_order(rng: &mut Rng) {
    let mut modifiers = ["ctrl", "alt", "shift"];
    let count = 1 + rng.below(modifiers.len());
    let key = rng.pick(&[
        "K", "F12", "home", "space", "period", "comma", "return", "t", "x", "-", "=", ">", "<",
    ]);
    let original = format!("{}-{key}", modifiers[..count].join("-"));
    for index in (1..count).rev() {
        modifiers.swap(index, rng.below(index + 1));
    }
    let separator = if key == "-" || rng.coin() { "-" } else { "+" };
    let reordered = format!(
        " {}{separator}{} ",
        modifiers[..count].join(separator).to_ascii_uppercase(),
        key.to_ascii_lowercase()
    );
    let expected = normalize_chord(&original);
    assert_eq!(
        normalize_chord(&reordered).ok(),
        expected.ok(),
        "input: {original:?}, variant: {reordered:?}"
    );
    check_idempotence(&original);
}

#[test]
fn normalizes_chords_consistently() {
    cases(|seed, rng| {
        check_idempotence(&arbitrary_chord(seed, rng));
        check_modifier_order(rng);
        let invalid = rng.pick(&[
            "ctrl-t",
            "shift-k",
            "ctrl-f9999",
            "ctrl-🦀",
            "ctrl-unknownkey",
            "alt-shift-k ctrl-x",
            "escape",
        ]);
        assert!(normalize_chord(invalid).is_err(), "input: {invalid:?}");
    });
}
