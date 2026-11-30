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
    fn titles_truncate_on_characters() {
        assert_eq!(truncated_title("short"), "short");
        let long = "ééééééééééééééééééééééééééé"; // 27 two-byte chars
        assert_eq!(truncated_title(long), format!("{}...", "é".repeat(22)));
    }
}
