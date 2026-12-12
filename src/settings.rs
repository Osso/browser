//! Search engines, URL entry parsing and other shell logic without UI.

use std::time::Duration;

use crate::prefs::Prefs;

mod tab_settings;
pub use tab_settings::TabSettings;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchBarMode {
    Dynamic,
    Static,
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SearchPanelSwitch {
    SameType,
    Any,
    None,
}

pub struct SidebarSearchSettings {
    pub bar_mode: SearchBarMode,
    pub panel_switch: SearchPanelSwitch,
    pub keep_on_tab_switch: bool,
    pub input_timeout: Duration,
}

impl SidebarSearchSettings {
    pub fn from_prefs(prefs: &Prefs) -> Self {
        let bar_mode = match prefs.str("search.bar_mode") {
            "dynamic" => SearchBarMode::Dynamic,
            "static" => SearchBarMode::Static,
            "none" => SearchBarMode::None,
            _ => unreachable!("preferences validate the search bar mode"),
        };
        let panel_switch = match prefs.str("search.panel_switch") {
            "same_type" => SearchPanelSwitch::SameType,
            "any" => SearchPanelSwitch::Any,
            "none" => SearchPanelSwitch::None,
            _ => unreachable!("preferences validate the search panel switch mode"),
        };
        Self {
            bar_mode,
            panel_switch,
            keep_on_tab_switch: prefs.bool("search.tab_switch"),
            input_timeout: Duration::from_millis(prefs.int("search.input_timeout") as u64),
        }
    }
}

#[cfg(any(test, feature = "panels"))]
#[derive(Default, PartialEq, Eq)]
pub struct SearchShortcut<'a> {
    pub ctrl: bool,
    pub alt: bool,
    pub meta: bool,
    pub key: &'a str,
}

#[cfg(any(test, feature = "panels"))]
impl<'a> SearchShortcut<'a> {
    pub fn parse(value: &'a str) -> Option<Self> {
        let mut shortcut = Self::default();
        for part in value.split('+').map(str::trim) {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" => shortcut.ctrl = true,
                "alt" => shortcut.alt = true,
                "meta" | "win" | "cmd" => shortcut.meta = true,
                _ if part.chars().count() == 1 && shortcut.key.is_empty() => shortcut.key = part,
                _ => return None,
            }
        }
        (!shortcut.key.is_empty()).then_some(shortcut)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SearchEngine {
    pub name: &'static str,
    pub shortcut: &'static str,
    url_template: &'static str,
}

impl SearchEngine {
    pub fn search_url(&self, query: &str) -> String {
        self.url_template.replace("%s", &urlencoding::encode(query))
    }
}

pub const SEARCH_ENGINES: &[SearchEngine] = &[
    SearchEngine {
        name: "Brave",
        shortcut: "b",
        url_template: "https://search.brave.com/search?q=%s",
    },
    SearchEngine {
        name: "Google",
        shortcut: "g",
        url_template: "https://www.google.com/search?q=%s",
    },
    SearchEngine {
        name: "YouTube",
        shortcut: "y",
        url_template: "https://www.youtube.com/results?search_query=%s",
    },
    SearchEngine {
        name: "Amazon",
        shortcut: "a",
        url_template: "https://www.amazon.com/s?k=%s",
    },
    SearchEngine {
        name: "DuckDuckGo",
        shortcut: "d",
        url_template: "https://duckduckgo.com/?q=%s",
    },
    SearchEngine {
        name: "Wikipedia",
        shortcut: "w",
        url_template: "https://en.wikipedia.org/wiki/Special:Search?search=%s",
    },
];

pub fn window_title(prefs: &Prefs, panel: &str, page: &str) -> String {
    let prefix = if prefs.bool("windows.mark_window") {
        prefs.str("windows.title_prefix").replace("%PN", panel)
    } else {
        String::new()
    };
    let suffix = if prefs.bool("windows.update_sidebar_title") {
        format!("{panel} — Browser")
    } else {
        "Browser".into()
    };
    if page.is_empty() {
        format!("{prefix}{suffix}")
    } else {
        format!("{prefix}{page} — {suffix}")
    }
}

pub enum AddressTarget<'q> {
    Url(String),
    Search {
        engine: &'static SearchEngine,
        query: &'q str,
        url: String,
    },
}

fn shortcut_search(query: &str) -> Option<(&'static SearchEngine, &str)> {
    let (prefix, rest) = query.split_once(' ')?;
    let engine = SEARCH_ENGINES.iter().find(|e| e.shortcut == prefix)?;
    Some((engine, rest.trim_start()))
}

#[derive(Clone, Debug, Default)]
pub struct Settings {
    /// Index into [`SEARCH_ENGINES`].
    pub default_engine: usize,
}

impl Settings {
    pub fn from_prefs(prefs: &Prefs) -> Self {
        let shortcut = prefs.str("search.default_engine");
        let default_engine = SEARCH_ENGINES
            .iter()
            .position(|engine| engine.shortcut == shortcut)
            .expect("preferences validate the search engine shortcut");
        Self { default_engine }
    }
}

fn has_explicit_address_scheme(input: &str) -> bool {
    input.contains("://")
        || input.split_once(':').is_some_and(|(scheme, _)| {
            scheme.eq_ignore_ascii_case("data") || scheme.eq_ignore_ascii_case("about")
        })
}

/// Turns URL bar text into a loadable URL: keeps explicit schemes, otherwise
/// assumes https.
pub fn normalized_url(input: &str) -> String {
    let input = input.trim();
    if has_explicit_address_scheme(input) {
        return input.to_string();
    }
    format!("https://{input}")
}

fn is_bracketed_ipv6_address(authority: &str) -> bool {
    let Some((address, suffix)) = authority.strip_prefix('[').and_then(|s| s.split_once(']'))
    else {
        return false;
    };
    let valid_port = suffix.is_empty()
        || suffix.strip_prefix(':').is_some_and(|port| {
            port.bytes().all(|byte| byte.is_ascii_digit()) && port.parse::<u16>().is_ok()
        });
    valid_port && address.parse::<std::net::Ipv6Addr>().is_ok()
}

/// Whether address bar text names a page rather than a search: it has a
/// scheme, or is one word that is `localhost`, an IP address or contains a
/// dot (optionally with a port and path).
pub fn looks_like_url(input: &str) -> bool {
    let input = input.trim();
    if has_explicit_address_scheme(input) {
        return true;
    }
    if input.is_empty() || input.contains(char::is_whitespace) {
        return false;
    }
    let authority = input.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.starts_with('[') {
        return is_bracketed_ipv6_address(authority);
    }
    let host = authority
        .rsplit_once(':')
        .map_or(authority, |(name, port)| {
            if port.chars().all(|c| c.is_ascii_digit()) {
                name
            } else {
                authority
            }
        });
    host.eq_ignore_ascii_case("localhost")
        || (host.contains('.') && !host.starts_with('.') && !host.ends_with('.'))
}

impl Settings {
    /// The URL to load for address bar text: a known shortcut prefix
    /// (`a lamp`) searches that engine, URL-like text loads as a URL,
    /// anything else searches the default engine.
    pub fn address_url(&self, input: &str) -> String {
        match self.resolve_address(input) {
            AddressTarget::Url(url) | AddressTarget::Search { url, .. } => url,
        }
    }

    /// Resolves the action and destination for address bar text together.
    pub fn resolve_address<'q>(&self, input: &'q str) -> AddressTarget<'q> {
        let query = input.trim();
        let (engine, query) = match shortcut_search(query) {
            Some(search) => search,
            None if looks_like_url(query) => return AddressTarget::Url(normalized_url(query)),
            None => (&SEARCH_ENGINES[self.default_engine], query),
        };
        AddressTarget::Search {
            engine,
            query,
            url: engine.search_url(query),
        }
    }
}

#[cfg(test)]
mod invariant_fuzz;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_search_settings_read_the_none_modes() {
        let directory = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
        for (name, value) in [("search.bar_mode", "none"), ("search.panel_switch", "none")] {
            prefs
                .set(name, crate::prefs::PrefValue::Str(value.into()))
                .unwrap();
        }
        let settings = SidebarSearchSettings::from_prefs(&prefs);
        assert_eq!(settings.bar_mode, SearchBarMode::None);
        assert_eq!(settings.panel_switch, SearchPanelSwitch::None);
    }

    #[test]
    fn search_shortcut_reads_modifiers_case_insensitively_and_one_key() {
        let parts = |text| SearchShortcut::parse(text).map(|s| (s.ctrl, s.alt, s.meta, s.key));
        assert_eq!(parts(" Ctrl + ALT + F "), Some((true, true, false, "F")));
        assert_eq!(parts("cmd+k"), Some((false, false, true, "k")));
        assert_eq!(parts("Win+k"), Some((false, false, true, "k")));
        for invalid in ["ctrl", "ctrl+a+b", "ctrl+ab", "shift+a"] {
            assert_eq!(parts(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn window_title_uses_sidebery_defaults_and_expands_the_panel_prefix() {
        use crate::prefs::PrefValue;

        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        assert!(!prefs.bool("windows.picker_previews"));
        assert_eq!(
            window_title(&prefs, "Reddit", "Reading"),
            "Reading — Reddit — Browser"
        );
        prefs
            .set("windows.mark_window", PrefValue::Bool(true))
            .unwrap();
        assert_eq!(
            window_title(&prefs, "Reddit", "Reading"),
            "[Sidebery] Reading — Reddit — Browser"
        );
        prefs
            .set("windows.title_prefix", PrefValue::Str("[%PN] ".into()))
            .unwrap();
        prefs
            .set("windows.update_sidebar_title", PrefValue::Bool(false))
            .unwrap();
        assert_eq!(
            window_title(&prefs, "Reddit", "Reading"),
            "[Reddit] Reading — Browser"
        );
    }

    #[test]
    fn validated_preference_selects_the_default_search_engine() {
        use crate::prefs::PrefValue;
        use std::time::{SystemTime, UNIX_EPOCH};

        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("browser-settings-{}-{nonce}", std::process::id()));
        let mut prefs = Prefs::load(dir.join("prefs.toml")).unwrap();
        for engine in SEARCH_ENGINES {
            prefs
                .set(
                    "search.default_engine",
                    PrefValue::Str(engine.shortcut.into()),
                )
                .unwrap();
            let settings = Settings::from_prefs(&prefs);
            assert_eq!(
                settings.address_url("desk lamp"),
                engine.search_url("desk lamp")
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn shortcut_prefix_selects_engine_and_strips_prefix() {
        let settings = Settings::default();
        assert_eq!(
            settings.address_url("g rust traits"),
            "https://www.google.com/search?q=rust%20traits"
        );
        assert_eq!(
            settings.address_url("w Paris"),
            "https://en.wikipedia.org/wiki/Special:Search?search=Paris"
        );
    }

    #[test]
    fn unknown_prefix_uses_default_engine_with_whole_query() {
        let settings = Settings { default_engine: 4 };
        assert_eq!(
            settings.address_url("  x marks the spot "),
            "https://duckduckgo.com/?q=x%20marks%20the%20spot"
        );
    }

    #[test]
    fn single_word_is_never_a_shortcut() {
        let settings = Settings::default();
        assert_eq!(
            settings.address_url("g"),
            "https://search.brave.com/search?q=g"
        );
    }

    #[test]
    fn urls_get_https_unless_they_have_a_scheme() {
        assert_eq!(normalized_url("example.com"), "https://example.com");
        assert_eq!(normalized_url(" http://a.b/c "), "http://a.b/c");
        assert_eq!(normalized_url("file:///tmp/x.html"), "file:///tmp/x.html");
        assert_eq!(normalized_url("about:blank"), "about:blank");
    }

    #[test]
    fn local_addresses_open_as_https_unless_search_is_explicit() {
        let settings = Settings::default();
        for input in [
            "tasks.localdomain",
            "tasks.localdomain:8443/path",
            "LOCALHOST",
            "LocalHost:8443/Catalog",
            "[::1]",
            "[::1]:8443/catalog",
            "[::ffff:192.0.2.1]?q=one#result",
        ] {
            assert_eq!(settings.address_url(input), format!("https://{input}"));
        }
        for input in [
            "[notes]",
            "[::1",
            "[::1]:65536",
            "[::1]:+80",
            "[::1]oops",
            "localhostish",
            "localhost:admin",
            ".example.com",
            "example.",
            "g LOCALHOST",
            "g tasks.localdomain",
            "g [::1]",
        ] {
            assert!(
                matches!(
                    settings.resolve_address(input),
                    AddressTarget::Search { .. }
                ),
                "{input}"
            );
        }
    }

    #[test]
    fn data_addresses_without_slashes_load_without_a_search() {
        let settings = Settings::default();
        for address in ["data:text/plain,hello", "DATA:text/plain,hello world"] {
            assert!(
                matches!(settings.resolve_address(address), AddressTarget::Url(url) if url == address)
            );
        }
        assert_eq!(
            settings.address_url("localhost:8080/x"),
            "https://localhost:8080/x"
        );
    }

    #[test]
    fn address_shortcuts_take_precedence_over_explicit_schemes() {
        let settings = Settings::default();
        assert_eq!(
            settings.address_url("  g   http://example.com  "),
            "https://www.google.com/search?q=http%3A%2F%2Fexample.com"
        );
        assert_eq!(
            settings.address_url("x http://example.com"),
            "x http://example.com"
        );
        assert_eq!(
            settings.address_url("g\trust"),
            "https://search.brave.com/search?q=g%09rust"
        );
    }

    #[test]
    fn address_bar_searches_with_shortcuts_and_loads_urls() {
        let settings = Settings::default();
        assert_eq!(
            settings.address_url("a desk lamp"),
            "https://www.amazon.com/s?k=desk%20lamp"
        );
        assert_eq!(
            settings.address_url("g rust.rs"),
            "https://www.google.com/search?q=rust.rs"
        );
        assert_eq!(
            settings.address_url("rust borrow checker"),
            "https://search.brave.com/search?q=rust%20borrow%20checker"
        );
        assert_eq!(
            settings.address_url("example.com/a?b=c"),
            "https://example.com/a?b=c"
        );
        assert_eq!(
            settings.address_url("localhost:8080/x"),
            "https://localhost:8080/x"
        );
        assert_eq!(settings.address_url("192.168.2.1"), "https://192.168.2.1");
        assert_eq!(settings.address_url("http://a.b/c d"), "http://a.b/c d");
        assert_eq!(
            settings.address_url("rust"),
            "https://search.brave.com/search?q=rust"
        );
        assert_eq!(
            settings.address_url("node.js tutorial"),
            "https://search.brave.com/search?q=node.js%20tutorial"
        );
    }
}
