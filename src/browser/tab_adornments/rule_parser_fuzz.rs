use super::{BadgeInput, BadgeRules, read_rule};
use crate::rule_parser_fuzz::{Rng, arbitrary_text, cases, regex_pattern};
use std::time::{Duration, Instant};

fn rule_text(seed: u64, rng: &mut Rng) -> (String, Option<bool>) {
    match seed % 4 {
        0 => (
            format!("title:{}; urgent", regex_pattern(seed / 4, rng)),
            None,
        ),
        1 => (
            format!("url:{}; value:.", regex_pattern(seed / 4, rng)),
            None,
        ),
        2 => invalid_rule(rng),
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
            None,
        ),
    }
}

fn invalid_rule(rng: &mut Rng) -> (String, Option<bool>) {
    let invalid = rng.pick(&[
        "bogus",
        "title:[",
        "url:(",
        "bg:not-a-color",
        "fg:#xyz",
        "minIdleTime:-1",
        "minIdleTime:18446744073709551616",
    ]);
    (format!("value:known; {invalid}"), Some(false))
}

#[test]
fn parses_and_matches_badges() {
    cases(|seed, rng| {
        let (text, expected) = rule_text(seed, rng);
        let rules = BadgeRules(read_rule(&text).into_iter().collect());
        if let Some(accepted) = expected {
            assert_eq!(!rules.0.is_empty(), accepted, "rule {text:?}");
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
