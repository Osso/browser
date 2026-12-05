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
    let pattern = rule
        .url
        .strip_prefix('/')
        .and_then(|url| url.strip_suffix('/'))
        .map(regex::Regex::new);
    let invalid_regex = pattern.as_ref().is_some_and(Result::is_err);
    assert_eq!(layout.validate().is_err(), invalid_regex, "rule: {rule:?}");
    let url = arbitrary_text(seed / 4, rng);
    let container = rng.pick(&["", "work", "界", "other"]);
    let top_level = rng.coin();
    let start = Instant::now();
    let url_matches = match pattern {
        Some(Ok(pattern)) => pattern.is_match(&url),
        Some(Err(_)) => false,
        None if rule.url.is_empty() => rule.container.is_some(),
        None => url.contains(&rule.url),
    };
    assert_eq!(
        rule.matches(&url, rule.container.as_deref(), true),
        url_matches
    );
    let container_matches = rule.container.as_deref().is_none_or(|id| id == container);
    let depth_matches = !rule.top_level_only || top_level;
    let expected = url_matches && container_matches && depth_matches && !rule.disabled;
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
        let rule = parse_rule(&text);
        assert_eq!(parse_rule(&format_rule(&rule)), rule, "input: {text:?}");
        let rules: Vec<_> = text.split_whitespace().map(parse_rule).collect();
        let rendered = rules.iter().map(format_rule).collect::<Vec<_>>().join(" ");
        assert_eq!(
            rendered
                .split_whitespace()
                .map(parse_rule)
                .collect::<Vec<_>>(),
            rules,
            "input: {text:?}"
        );
        for rule in rules {
            check_routing(rule, seed, rng);
        }
    });
}
