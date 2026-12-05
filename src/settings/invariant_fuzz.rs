//! Deterministic grammar-based fuzz of the address bar's pure resolver.

use super::{AddressTarget, SEARCH_ENGINES, SearchEngine, Settings, normalized_url};
use url::Url;

const SEEDS: u64 = 8192;
const SCHEMES: &[&str] = &[
    "", "http://", "https://", "HTTP://", "ftp://", "file://", "about:", "data:", "mailto:", "://",
    "https:",
];
const HOSTS: &[&str] = &[
    "",
    "localhost",
    "LOCALHOST",
    "tasks.localdomain",
    "example.com",
    "bücher.example",
    "xn--bcher-kva.example",
    "192.0.2.1",
    "999.0.0.1",
    "[::1]",
    "[2001:db8::1]",
    "[::ffff:192.0.2.1]",
    "[::1",
    "::1",
    "a..b",
    ".example",
    "example.",
    "%",
];
const PORTS: &[&str] = &[
    "",
    ":0",
    ":80",
    ":8443",
    ":65535",
    ":65536",
    ":99999999",
    ":-1",
    ":+80",
    ":",
];
const PATHS: &[&str] = &[
    "",
    "/",
    "/Catalog",
    "/café/猫",
    "/a b",
    "/%",
    "/%20",
    "/../a",
    "text/plain,hello",
];
const QUERIES: &[&str] = &["", "?", "?q=one&x=2", "?q=猫 + %", "?a=%GG", "#", "#frag"];
const TEXT: &[&str] = &[
    "",
    "%",
    "#",
    "?",
    " ",
    "\t",
    "\n",
    "\r",
    "\0",
    "\u{7f}",
    "\u{2028}",
    "é",
    "猫",
    "🦀",
    "desk lamp",
    "g ",
    "x ",
];
const PADDING: &[&str] = &["", " ", "\t", "\n", "\u{2003}"];

/// Xorshift64; each seed independently reproduces one input.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick<'a>(&mut self, fragments: &[&'a str]) -> &'a str {
        fragments[self.below(fragments.len())]
    }
}

fn mixed_fragments(rng: &mut Rng) -> String {
    let groups = [SCHEMES, HOSTS, PORTS, PATHS, QUERIES, TEXT];
    let count = rng.below(9);
    (0..count)
        .map(|_| {
            let group = rng.below(groups.len());
            rng.pick(groups[group])
        })
        .collect()
}

fn grammar_input(rng: &mut Rng) -> String {
    match rng.below(4) {
        0 => [
            rng.pick(PADDING),
            rng.pick(SCHEMES),
            rng.pick(HOSTS),
            rng.pick(PORTS),
            rng.pick(PATHS),
            rng.pick(QUERIES),
            rng.pick(PADDING),
        ]
        .concat(),
        1 => {
            let engine = &SEARCH_ENGINES[rng.below(SEARCH_ENGINES.len())];
            format!("{} {}", engine.shortcut, mixed_fragments(rng))
        }
        2 if rng.below(32) == 0 => mixed_fragments(rng).repeat(1024),
        _ => mixed_fragments(rng),
    }
}

fn expected_shortcut(input: &str) -> Option<(&'static SearchEngine, &str)> {
    for engine in SEARCH_ENGINES {
        if let Some(rest) = input
            .strip_prefix(engine.shortcut)
            .and_then(|s| s.strip_prefix(' '))
        {
            return Some((engine, rest.trim_start()));
        }
    }
    None
}

fn check_target(settings: &Settings, input: &str) {
    let trimmed = input.trim();
    let shortcut = expected_shortcut(trimmed);
    let url = match settings.resolve_address(input) {
        AddressTarget::Url(url) => {
            assert!(shortcut.is_none(), "explicit search shortcut must search");
            url
        }
        AddressTarget::Search { engine, query, url } => {
            let default = &SEARCH_ENGINES[settings.default_engine];
            let (expected_engine, expected_query) = shortcut.unwrap_or((default, trimmed));
            assert_eq!(engine, expected_engine);
            assert_eq!(query, expected_query);
            let encoded = urlencoding::encode(expected_query);
            assert_eq!(url, expected_engine.url_template.replace("%s", &encoded));
            assert!(Url::parse(&url).is_ok(), "invalid search URL {url:?}");
            url
        }
    };
    assert_eq!(settings.address_url(input), url);
    // Unparseable navigation attempts are passed to WebKit, not searched.
    if let Ok(parsed) = Url::parse(&url)
        && matches!(parsed.scheme(), "http" | "https")
    {
        assert_eq!(normalized_url(&url), url);
        assert_eq!(settings.address_url(&url), url);
    }
}

#[test]
fn address_resolver_follows_normalization_invariants() {
    for seed in 1..=SEEDS {
        let mut rng = Rng::new(seed);
        let settings = Settings {
            default_engine: rng.below(SEARCH_ENGINES.len()),
        };
        let input = grammar_input(&mut rng);
        std::panic::catch_unwind(|| check_target(&settings, &input)).unwrap_or_else(|_| {
            panic!(
                "seed {seed}, engine {}, input {input:?}",
                settings.default_engine
            )
        });
    }
}

#[test]
fn documented_toolbar_addresses_stay_equivalent() {
    let settings = Settings::default();
    // Compare parsed destinations: WebKit folds hostname case and adds a root slash.
    for (input, expected) in [
        ("a lamp", "https://www.amazon.com/s?k=lamp"),
        ("g rust", "https://www.google.com/search?q=rust"),
        (
            "rust traits",
            "https://search.brave.com/search?q=rust%20traits",
        ),
        ("example.com", "https://example.com"),
        ("tasks.localdomain", "https://tasks.localdomain"),
        ("LOCALHOST:8443/Catalog", "https://localhost:8443/Catalog"),
        ("[::1]:8443/catalog", "https://[::1]:8443/catalog"),
        ("data:text/plain,hello", "data:text/plain,hello"),
    ] {
        let actual = settings.address_url(input);
        assert_eq!(
            Url::parse(&actual).unwrap(),
            Url::parse(expected).unwrap(),
            "input {input:?}"
        );
    }
}
