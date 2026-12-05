use super::{BadgeInput, BadgeRule, BadgeRules, read_rule};
use crate::rule_parser_fuzz::{Rng, arbitrary_text, cases, regex_pattern};
use std::time::{Duration, Instant};

fn rule_text(seed: u64, rng: &mut Rng) -> (String, bool) {
    match seed {
        0 => return (String::new(), false),
        1 => return (" \t\n\u{2003}".into(), false),
        _ => (),
    }
    match seed % 4 {
        0 => (
            format!("title:{}; urgent", regex_pattern(seed / 4, rng)),
            false,
        ),
        1 => (
            format!("url:{}; value:.", regex_pattern(seed / 4, rng)),
            false,
        ),
        2 => (format!("value:known; {}", invalid_option(rng)), true),
        _ => (
            rng.fragments(
                &[
                    "normal",
                    "pinned",
                    "urgent",
                    "notify",
                    "value:🦀",
                    "bg:#fff",
                    "fg:blue",
                    "minIdleTime:20",
                    "",
                    " \t",
                    "title:(?<v>[0-9]+)",
                ],
                "; ",
            ),
            false,
        ),
    }
}

fn invalid_option(rng: &mut Rng) -> &'static str {
    rng.pick(&[
        "bogus",
        "title:[",
        "url:(",
        "title:a{999999999999999999999}",
        "bg:not-a-color",
        "fg:#xyz",
        "minIdleTime:-1",
        "minIdleTime:18446744073709551616",
    ])
}

fn check_rejection(text: &str, rules: &BadgeRules) {
    let (_, option) = text.split_once("; ").expect("known-valid rule prefix");
    assert!(
        BadgeRule::default().parse_option(option).is_err(),
        "option {option:?}"
    );
    assert!(rules.0.is_empty(), "rule {text:?}");
}

fn check_capture(seed: u64, rng: &mut Rng) {
    let text = r"title:^\((?<v>[0-9]+)\)$|^\[(?P<v>[0-9]+)\]$; value:fallback";
    let rules = BadgeRules(vec![read_rule(text).expect("valid named alternatives")]);
    let value = (seed + rng.below(1000) as u64).to_string();
    let title = if rng.coin() {
        format!("({value})")
    } else {
        format!("[{value}]")
    };
    let input = BadgeInput {
        title: &title,
        url: "",
        active: false,
        unloaded: false,
        pinned: rng.coin(),
        title_idle: None,
    };
    let badge = rules.matching(&input).expect("capture must match");
    assert_eq!(badge.value, Some(value.as_str()));
}

#[test]
fn parses_and_matches_badges() {
    cases(|seed, rng| {
        if seed % 10 == 0 {
            check_capture(seed, rng);
        }
        let (text, invalid) = rule_text(seed, rng);
        let rules = BadgeRules(read_rule(&text).into_iter().collect());
        if invalid {
            check_rejection(&text, &rules);
        }
        if text.trim().is_empty() {
            assert!(rules.0.is_empty());
        }
        let title = arbitrary_text(seed / 4, rng);
        let url = arbitrary_text(seed / 4, rng);
        let input = BadgeInput {
            title: &title,
            url: &url,
            active: rng.coin(),
            unloaded: rng.coin(),
            pinned: rng.coin(),
            title_idle: rng
                .coin()
                .then(|| Duration::from_millis(rng.below(100) as u64)),
        };
        let start = Instant::now();
        let _ = rules.matching(&input);
        assert!(
            start.elapsed() < Duration::from_secs(1),
            "slow badge match: {text:?}"
        );
    });
}
