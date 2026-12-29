use std::collections::HashSet;
use std::sync::LazyLock;

use regex::{Captures, Regex};

use crate::bookmarks::{SavedBookmark, TabBookmark};
use crate::browser::bookmarks_panel::bookmarkable_url;
use crate::browser::tab_menu::captured_link;

static CLIPBOARD_LINK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)<a\b[^>]*\bhref\s*=\s*"(?P<html_url>[^"]+)"[^>]*>(?P<html_title>.*?)</a>|\[(?P<md_title>[^\]]*)\]\((?P<md_url>(?:[^()\s]|\([^()\s]*\))+)\)|(?P<url>[a-z][a-z0-9+.\-]*:[^\s<>]+)"#)
        .expect("valid clipboard link expression")
});

pub(super) fn parse_bookmark_clipboard(text: &str) -> Vec<SavedBookmark> {
    let mut items = Vec::new();
    let mut ancestors = Vec::new();
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        append_clipboard_line(line, &mut items, &mut ancestors);
    }
    let items = with_link_descendants(items);
    SavedBookmark::from_tabs(&items, true)
}

fn append_clipboard_line(
    line: &str,
    items: &mut Vec<TabBookmark>,
    ancestors: &mut Vec<(usize, u64)>,
) {
    let indent = line.len() - line.trim_start().len();
    while ancestors.last().is_some_and(|&(depth, _)| depth >= indent) {
        ancestors.pop();
    }
    let parent = ancestors.last().map(|&(_, id)| id);
    let links = CLIPBOARD_LINK.captures_iter(line).filter_map(read_link);
    let start = items.len();
    for (title, url) in links {
        push_item(items, parent, title, Some(url));
    }
    if items.len() == start {
        push_item(
            items,
            parent,
            line.trim().trim_start_matches("- ").to_owned(),
            None,
        );
    }
    if let Some(last) = items.last() {
        ancestors.push((indent, last.id));
    }
}

fn push_item(
    items: &mut Vec<TabBookmark>,
    parent: Option<u64>,
    title: String,
    url: Option<String>,
) {
    items.push(TabBookmark {
        id: items.len() as u64,
        parent,
        title,
        url,
        details: None,
    });
}

fn read_link(parts: Captures<'_>) -> Option<(String, String)> {
    let (url, title) = captured_link(&parts)?;
    if !bookmarkable_url(&url) {
        return None;
    }
    Some((title.unwrap_or_else(|| url.clone()), url))
}

fn with_link_descendants(items: Vec<TabBookmark>) -> Vec<TabBookmark> {
    let mut active_folders = HashSet::new();
    for item in items.iter().rev() {
        let connected = item.url.is_some() || active_folders.contains(&item.id);
        if connected && let Some(parent) = item.parent {
            active_folders.insert(parent);
        }
    }
    items
        .into_iter()
        .filter(|item| item.url.is_some() || active_folders.contains(&item.id))
        .collect()
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use super::parse_bookmark_clipboard;
    use crate::bookmarks::{Bookmarks, Kind, OTHER};

    #[test]
    fn a_pasted_link_keeps_its_whole_address() {
        let entries = parse_bookmark_clipboard(concat!(
            "[Mercury](https://example.test/wiki/Mercury_(planet))\n",
            r#"<a href="https://example.test/?a=1&amp;b=2">A &amp; B</a>"#
        ));
        let links: Vec<_> = entries
            .iter()
            .map(|entry| (entry.title.as_str(), entry.url.as_deref().unwrap()))
            .collect();
        assert_eq!(
            links,
            [
                ("Mercury", "https://example.test/wiki/Mercury_(planet)"),
                ("A & B", "https://example.test/?a=1&b=2")
            ]
        );
    }

    #[test]
    fn saved_clipboard_tree_keeps_nested_folders_html_and_markdown_links() {
        let entries = parse_bookmark_clipboard(concat!(
            "Research\n  - [Named](https://example.test/one)\n  - Notes\n    ",
            "<a href=\"https://example.test/two\">HTML</a>\n",
            "Unused\n  Just a label\nhttps://example.test/end\n"
        ));
        let mut tree = Bookmarks::default();
        tree.insert_saved(OTHER, &entries, 37).unwrap();
        let root = tree.children(OTHER);
        assert_eq!(
            root.iter()
                .map(|entry| entry.title.as_str())
                .collect::<Vec<_>>(),
            ["Research", "https://example.test/end"]
        );
        let children = tree.children(root[0].id);
        assert_eq!(children[0].url.as_deref(), Some("https://example.test/one"));
        assert_eq!(
            (children[1].kind, children[1].title.as_str()),
            (Kind::Folder, "Notes")
        );
        let nested = tree.children(children[1].id);
        assert_eq!(
            (nested[0].title.as_str(), nested[0].url.as_deref()),
            ("HTML", Some("https://example.test/two"))
        );
    }
}
