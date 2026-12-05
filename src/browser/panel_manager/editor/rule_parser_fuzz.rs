use super::{format_rule, parse_rule};
use crate::panel_layout::{DEFAULT_NAV_LAYOUT, MoveRule, Panel, PanelLayout};
use crate::rule_parser_fuzz::{Rng, arbitrary_text, cases, regex_pattern};
use std::time::{Duration, Instant};

fn rule_text(seed: u64, rng: &mut Rng) -> String {
    let prefix = rng.pick(&["", "off:", "top:", "off:top:"]);
    let container = rng.pick(&["", "container:@", "container:work@", "container:界@"]);
    let url = match seed % 4 {
        0 => format!("/{}/", regex_pattern(seed / 4, rng)),
        1 => rng.fragments(
            &[
                "https://",
                "example",
                "界",
                "/",
                "?",
                "off:",
                "@",
                "top:",
                "container:",
                " ",
            ],
            "",
        ),
        2 => rng
            .pick(&["", "example.org", "https://例.example", " /", "//", "\t"])
            .into(),
        _ => rng
            .pick(&["", "example.org", "/[/", "/(/", "/a{999999999999999999}/"])
            .into(),
    };
    format!("{prefix}{container}{url}")
}

fn check_routing(rule: MoveRule, seed: u64, rng: &mut Rng) {
    let mut layout = PanelLayout::default();
    let destination = layout.insert(Panel {
        move_rules: vec![rule.clone()],
        ..Panel::default()
    });
    let invalid_regex = rule
        .url
        .strip_prefix('/')
        .and_then(|url| url.strip_suffix('/'))
        .is_some_and(|pattern| regex::Regex::new(pattern).is_err());
    assert_eq!(layout.validate().is_err(), invalid_regex, "rule: {rule:?}");
    let url = arbitrary_text(seed / 4, rng);
    let container = rng.pick(&["", "work", "界", "other"]);
    let top_level = rng.coin();
    let start = Instant::now();
    let expected = rule.matches(&url, Some(container), top_level) && !rule.disabled;
    let routed = layout.route_tab(DEFAULT_NAV_LAYOUT, 0, &url, Some(container), top_level);
    assert_eq!(routed, expected.then_some(destination), "rule: {rule:?}");
    assert!(
        start.elapsed() < Duration::from_secs(1),
        "slow routing rule: {rule:?}"
    );
}

#[test]
fn parses_round_trips_and_routes_move_rules() {
    cases(|seed, rng| {
        let text = rule_text(seed, rng);
        for token in text.split_whitespace() {
            let rule = parse_rule(token);
            let rendered = format_rule(&rule);
            assert_eq!(
                parse_rule(&rendered),
                rule,
                "input: {token:?}, rendered: {rendered:?}"
            );
            check_routing(rule, seed, rng);
        }
    });
}
