//! The offline Python generator owns EasyList syntax; Rust consumes its JSON assets.

use std::collections::HashMap;
use std::panic::catch_unwind;

use regex::Regex;
use serde_json::{Value, json};

use super::webkit_rules_from_assets;

const SEEDS: u64 = 4096;
const HOSTS: &[&str] = &[
    "sample.example",
    "xn--bcher-kva.example",
    "ad-site.test",
    "sub.other.test",
];
const SELECTORS: &[&str] = &[
    ".ad",
    "#banner",
    "div > .ad",
    "[title=\"広告\"]",
    "[title=\"a\u{2028}b\"]",
    "div:has(> .ad)",
];
const INVALID: &[&str] = &[
    "",
    "null",
    "true",
    "[1]",
    "{",
    "{\"host.test\":[null]}",
    "! comment",
    "site.test##.ad",
    "site.test#@#.ad",
];

struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

fn translate(seed: u64, rules: &str, exceptions: &str) -> Result<Vec<u8>, serde_json::Error> {
    catch_unwind(|| webkit_rules_from_assets(rules, exceptions))
        .unwrap_or_else(|_| panic!("seed {seed}: consumer panicked for {rules:?}, {exceptions:?}"))
}

struct Case {
    host: &'static str,
    disabled: String,
    selectors: Vec<String>,
}

impl Case {
    fn new(rng: &mut Rng) -> Self {
        let host = HOSTS[rng.below(HOSTS.len())];
        let disabled = format!(
            "{}.{}",
            ["ads", "deep.ads", "xn--bcher-kva"][rng.below(3)],
            host
        );
        let selector = SELECTORS[rng.below(SELECTORS.len())].to_owned();
        let additional = format!(".{}", "a".repeat(1 + rng.below(1023)));
        Self {
            host,
            disabled,
            selectors: vec![selector, additional],
        }
    }

    fn urls(&self) -> [(String, bool); 12] {
        let host = self.host;
        let disabled = &self.disabled;
        [
            (format!("https://{host}/"), true),
            (format!("http://other.{host}:80/path"), true),
            (format!("https://{disabled}/"), false),
            (format!("https://sub.{disabled}:443/ad"), false),
            (format!("https://not{disabled}/"), true),
            (format!("https://{host}.invalid/"), false),
            // WHATWG hosts allow symbol characters in subdomain labels.
            (format!("https://a~b.{host}/"), true),
            (format!("https://x!y.{disabled}/"), false),
            // Frame URLs keep any userinfo before the host.
            (format!("https://u:p@{host}/"), true),
            (format!("https://u@sub.{disabled}/"), false),
            // A fully qualified host keeps its trailing dot in the URL.
            (format!("https://{host}./"), true),
            (format!("https://sub.{disabled}.:8443/"), false),
        ]
    }
}

fn compiled_pattern<'a>(cache: &'a mut HashMap<String, Regex>, rule: &Value) -> &'a Regex {
    let pattern = rule["trigger"]["if-frame-url"][0].as_str().unwrap();
    cache
        .entry(pattern.to_owned())
        .or_insert_with(|| Regex::new(pattern).unwrap())
}

// Interpret just the two emitted WebKit actions, in order, on the frame URL.
// This checks the translation, not WebKit's CSS or regular expression engine.
fn hidden(rules: &[Value], url: &str, cache: &mut HashMap<String, Regex>) -> bool {
    let mut hidden = false;
    for rule in rules {
        if !compiled_pattern(cache, rule).is_match(url) {
            continue;
        }
        hidden = match rule["action"]["type"].as_str().unwrap() {
            "css-display-none" => true,
            "ignore-previous-rules" => false,
            other => panic!("unexpected action {other}"),
        };
    }
    hidden
}

#[test]
fn fuzz_cosmetic_asset_translation() {
    let mut patterns = HashMap::new();
    for seed in 1..=SEEDS {
        let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
        let case = Case::new(&mut rng);
        let source = json!({case.host: case.selectors}).to_string();
        let exceptions = json!([case.disabled]).to_string();
        let translated = translate(seed, &source, &exceptions)
            .unwrap_or_else(|error| panic!("seed {seed}: {source}, {exceptions}: {error}"));
        let rules: Vec<Value> = serde_json::from_slice(&translated).unwrap();
        assert_eq!(rules.len(), 2, "seed {seed}: {source}, {exceptions}");
        assert_eq!(
            rules[0]["action"]["selector"],
            case.selectors.join(","),
            "seed {seed}: {source}"
        );
        for (url, expected) in case.urls() {
            assert_eq!(
                hidden(&rules, &url, &mut patterns),
                expected,
                "seed {seed}: {url}, {rules:?}"
            );
        }
        let invalid = INVALID[rng.below(INVALID.len())];
        assert!(
            translate(seed, invalid, &exceptions).is_err(),
            "seed {seed}: accepted rules {invalid:?}"
        );
        assert!(
            translate(seed, &source, invalid).is_err(),
            "seed {seed}: accepted exceptions {invalid:?}"
        );
    }
}
