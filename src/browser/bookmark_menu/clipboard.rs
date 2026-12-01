use crate::bookmarks::SavedBookmark;
use crate::browser::bookmarks_panel::bookmarkable_url;

pub(super) fn parse_bookmark_clipboard(text: &str) -> Vec<SavedBookmark> {
    text.lines().filter_map(parse_bookmark_line).collect()
}

fn parse_bookmark_line(line: &str) -> Option<SavedBookmark> {
    let line = line.trim();
    let line = line.strip_prefix("- ").unwrap_or(line);
    let named = line
        .strip_prefix('[')
        .and_then(|line| line.strip_suffix(')'));
    let (title, url) = named
        .and_then(|line| line.split_once("]("))
        .unwrap_or((line, line));
    bookmarkable_url(url).then(|| SavedBookmark::link(title.into(), url.into()))
}

#[cfg(test)]
mod tests {
    use super::parse_bookmark_clipboard;

    #[test]
    fn bookmark_clipboard_accepts_urls_and_markdown_titles_in_input_order() {
        let entries = parse_bookmark_clipboard(
            "not a link\nhttps://example.test/one\n- [Named](https://example.test/two)\n",
        );
        let links: Vec<_> = entries
            .iter()
            .map(|entry| (entry.title.as_str(), entry.url.as_deref()))
            .collect();
        assert_eq!(
            links,
            [
                ("https://example.test/one", Some("https://example.test/one")),
                ("Named", Some("https://example.test/two"))
            ]
        );
    }
}
