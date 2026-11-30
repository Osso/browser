//! Search engines, URL entry parsing and other shell logic without UI.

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

#[derive(Clone, Debug)]
pub struct Settings {
    /// Index into [`SEARCH_ENGINES`].
    pub default_engine: usize,
}

impl Default for Settings {
    fn default() -> Self {
        Self { default_engine: 0 }
    }
}

impl Settings {
    /// Splits a `"<shortcut> <query>"` prefix off `query`; without a known
    /// shortcut the whole trimmed query goes to the default engine.
    pub fn resolve_engine<'q>(&self, query: &'q str) -> (&'static SearchEngine, &'q str) {
        let query = query.trim();
        if let Some((prefix, rest)) = query.split_once(' ')
            && let Some(engine) = SEARCH_ENGINES.iter().find(|e| e.shortcut == prefix)
        {
            return (engine, rest.trim_start());
        }
        (&SEARCH_ENGINES[self.default_engine], query)
    }

    pub fn search_url(&self, query: &str) -> String {
        let (engine, query) = self.resolve_engine(query);
        engine.search_url(query)
    }
}

/// Turns URL bar text into a loadable URL: keeps explicit schemes, otherwise
/// assumes https.
pub fn normalized_url(input: &str) -> String {
    let input = input.trim();
    if input.contains("://") || input.starts_with("about:") {
        return input.to_string();
    }
    format!("https://{input}")
}

/// Whether address bar text names a page rather than a search: it has a
/// scheme, or is one word that is `localhost`, an IP address or contains a
/// dot (optionally with a port and path).
pub fn looks_like_url(input: &str) -> bool {
    let input = input.trim();
    if input.contains("://") || input.starts_with("about:") {
        return true;
    }
    if input.is_empty() || input.contains(char::is_whitespace) {
        return false;
    }
    let host = input.split(['/', '?', '#']).next().unwrap_or_default();
    let host = host.rsplit_once(':').map_or(host, |(name, port)| {
        if port.chars().all(|c| c.is_ascii_digit()) {
            name
        } else {
            host
        }
    });
    host == "localhost" || (host.contains('.') && !host.starts_with('.') && !host.ends_with('.'))
}

impl Settings {
    /// The URL to load for address bar text: a known shortcut prefix
    /// (`a lamp`) searches that engine, URL-like text loads as a URL,
    /// anything else searches the default engine.
    pub fn address_url(&self, input: &str) -> String {
        let (engine, query) = self.resolve_engine(input);
        let shortcut = query.len() < input.trim().len();
        if !shortcut && looks_like_url(input) {
            return normalized_url(input);
        }
        engine.search_url(query)
    }
}

/// Shortens a tab title to 25 characters, counting characters not bytes.
pub fn truncated_title(title: &str) -> String {
    if title.chars().count() > 25 {
        let head: String = title.chars().take(22).collect();
        return format!("{head}...");
    }
    title.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcut_prefix_selects_engine_and_strips_prefix() {
        let settings = Settings::default();
        assert_eq!(
            settings.search_url("g rust traits"),
            "https://www.google.com/search?q=rust%20traits"
        );
        assert_eq!(
            settings.search_url("w Paris"),
            "https://en.wikipedia.org/wiki/Special:Search?search=Paris"
        );
    }

    #[test]
    fn unknown_prefix_uses_default_engine_with_whole_query() {
        let settings = Settings { default_engine: 4 };
        assert_eq!(
            settings.search_url("  x marks the spot "),
            "https://duckduckgo.com/?q=x%20marks%20the%20spot"
        );
    }

    #[test]
    fn single_word_is_never_a_shortcut() {
        let settings = Settings::default();
        let (engine, query) = settings.resolve_engine("g");
        assert_eq!(engine.name, "Brave");
        assert_eq!(query, "g");
    }

    #[test]
    fn urls_get_https_unless_they_have_a_scheme() {
        assert_eq!(normalized_url("example.com"), "https://example.com");
        assert_eq!(normalized_url(" http://a.b/c "), "http://a.b/c");
        assert_eq!(normalized_url("file:///tmp/x.html"), "file:///tmp/x.html");
        assert_eq!(normalized_url("about:blank"), "about:blank");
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

    #[test]
    fn titles_truncate_on_characters() {
        assert_eq!(truncated_title("short"), "short");
        let long = "ééééééééééééééééééééééééééé"; // 27 two-byte chars
        assert_eq!(truncated_title(long), format!("{}...", "é".repeat(22)));
    }
}
