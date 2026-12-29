use std::sync::LazyLock;

use gpui_kit::{Context, Window};
use regex::Regex;
use url::Url;

use super::Browser;
use crate::browser::{GROUP_URL, TabState, html_references, tab_lifecycle::ViewLifecycle};
use crate::engine::TabId;
use crate::settings::Settings;
use crate::tabs::{PanelId, Placement, TabPosition};

const CLIPBOARD_URL: &str = r"(?-u:[0-9A-Za-z-]{1,63}:[\w.~:?#@!%$&'()*+,;=-]*(?:[/;:,@]+[\w.~:?#@!%$&'()*+,;=-]+)+|about:[\w-]+)";

static LINKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r#"href="(?P<html_url>{CLIPBOARD_URL})"[^>]*>(?P<html_title>.*?)</a>|\[(?P<md_title>.*?)\]\((?P<md_url>{CLIPBOARD_URL})\)|(?P<url>{CLIPBOARD_URL})"#
    ))
    .expect("valid clipboard link expression")
});

struct PastedTab {
    url: Option<String>,
    title: String,
    indent: usize,
}

#[derive(Clone, Copy)]
struct PasteTarget {
    panel: PanelId,
    position: Option<TabPosition>,
}

impl Browser {
    pub(super) fn paste_tabs(
        &mut self,
        ids: &[TabId],
        panel: Option<PanelId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let Some(mut target) = self.paste_target(ids, panel) else {
            return;
        };
        let pinned = ids
            .last()
            .is_some_and(|&id| panel.is_none() && self.tree.is_pinned(id));
        let mut items = read_clipboard_tabs(&text);
        if let [item] = items.as_mut_slice()
            && item.url.is_none()
        {
            let settings = Settings::from_prefs(&self.prefs.borrow());
            item.url = Some(settings.address_url(&item.title));
            if pinned {
                target.position = None;
            }
            let id = self.add_pasted_tab(items.remove(0), target, None);
            self.wake_tab(id, window, cx);
            return;
        }
        let mut ancestors = Vec::new();
        for item in remove_empty_headings(items) {
            trim_ancestors(&mut ancestors, item.indent);
            let indent = item.indent;
            let parent = ancestors.last().map(|&(_, id)| id).filter(|_| !pinned);
            let id = self.add_pasted_tab(item, target, parent);
            if parent.is_none() {
                target.position = self.tree.position(id).map(TabPosition::after);
            }
            ancestors.push((indent, id));
        }
    }

    fn paste_target(&self, ids: &[TabId], panel: Option<PanelId>) -> Option<PasteTarget> {
        if let Some(panel) = panel {
            return Some(PasteTarget {
                panel,
                position: None,
            });
        }
        let position = self.tree.position(*ids.last()?)?.after();
        Some(PasteTarget {
            panel: position.panel,
            position: Some(position),
        })
    }

    fn add_pasted_tab(
        &mut self,
        item: PastedTab,
        target: PasteTarget,
        parent: Option<TabId>,
    ) -> TabId {
        let id = self.engine.allocate_tab_id();
        let placement = parent.map_or(Placement::PanelEnd, Placement::LastChildOf);
        self.tree.insert(id, target.panel, placement);
        if let Some(position) = target.position.filter(|_| parent.is_none()) {
            self.tree.place_tab(id, position);
        }
        let url = item.url.unwrap_or_else(|| GROUP_URL.to_owned());
        #[cfg(feature = "containers")]
        let container = self
            .containers
            .assigned(&url)
            .cloned()
            .or_else(|| self.panel_default_container(target.panel));
        #[cfg(not(feature = "containers"))]
        let container = None;
        self.tabs.insert(
            id,
            TabState {
                title: item.title.into(),
                url,
                container,
                view: ViewLifecycle::Unloaded,
                ..TabState::default()
            },
        );
        self.mark_background_tab_opened(id);
        id
    }
}

fn trim_ancestors(ancestors: &mut Vec<(usize, TabId)>, indent: usize) {
    while ancestors.last().is_some_and(|&(depth, _)| depth >= indent) {
        ancestors.pop();
    }
}

fn read_clipboard_tabs(text: &str) -> Vec<PastedTab> {
    let mut items = Vec::new();
    for line in text.lines() {
        let title = line.trim().trim_start_matches("- ");
        if title.is_empty() {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let before = items.len();
        items.extend(
            LINKS
                .captures_iter(line)
                .filter_map(|parts| link_from_capture(parts, indent)),
        );
        if before == items.len() {
            items.push(PastedTab {
                url: None,
                title: title.to_owned(),
                indent,
            });
        }
    }
    items
}

fn link_from_capture(parts: regex::Captures<'_>, indent: usize) -> Option<PastedTab> {
    let (raw, label) = captured_link(&parts)?;
    let url = Url::parse(&raw).ok()?.to_string();
    let title = label.unwrap_or_else(|| clipboard_link_title(&url));
    Some(PastedTab {
        url: Some(url),
        title,
        indent,
    })
}

/// The address and the label, if it has one, of a pasted HTML, Markdown or plain link.
pub(in crate::browser) fn captured_link(
    parts: &regex::Captures<'_>,
) -> Option<(String, Option<String>)> {
    let text = |name| parts.name(name).map(|value| value.as_str());
    let (url, label) = if let Some(url) = text("html_url") {
        let label = text("html_title").map(|label| html_references::decode(label).into_owned());
        (html_references::decode(url).into_owned(), label)
    } else {
        let url = text("md_url").or_else(|| text("url"))?;
        (url.to_owned(), text("md_title").map(str::to_owned))
    };
    Some((url, label.filter(|label| !label.is_empty())))
}

fn clipboard_link_title(url: &str) -> String {
    if url.starts_with("file:")
        && let Some((_, file)) = url.rsplit_once('/')
        && let Ok(name) = urlencoding::decode(file)
    {
        return name.into_owned();
    }
    url.to_owned()
}

fn remove_empty_headings(items: Vec<PastedTab>) -> Vec<PastedTab> {
    let mut next: Vec<PastedTab> = Vec::with_capacity(items.len());
    for item in items.into_iter().rev() {
        let has_children = next.last().is_some_and(|child| child.indent > item.indent);
        if item.url.is_some() || has_children {
            next.push(item);
        }
    }
    next.reverse();
    next
}

#[cfg(test)]
mod tests {
    use super::{read_clipboard_tabs, remove_empty_headings, trim_ancestors};

    #[test]
    fn clipboard_keeps_non_http_links_and_their_titles() {
        let text = r#"file:///tmp/Field%20Notes.txt
  <a href="ftp://example.org/notes" target="_blank">Archive</a>
  [Mail](mailto:reports@example.org)
about:config data:text/plain,Hello"#;
        let items = read_clipboard_tabs(text);
        let parsed: Vec<_> = items
            .iter()
            .map(|item| {
                (
                    item.title.as_str(),
                    item.url.as_deref().unwrap(),
                    item.indent,
                )
            })
            .collect();
        assert_eq!(
            parsed,
            [
                ("Field Notes.txt", "file:///tmp/Field%20Notes.txt", 0),
                ("Archive", "ftp://example.org/notes", 2),
                ("Mail", "mailto:reports@example.org", 2),
                ("about:config", "about:config", 0),
                ("data:text/plain,Hello", "data:text/plain,Hello", 0),
            ]
        );
    }

    #[test]
    fn clipboard_keeps_headings_above_links_and_drops_empty_folders() {
        let items = remove_empty_headings(read_clipboard_tabs(
            "Research\n  Empty\n  Bookmarks\n    https://example.org/notes\nUnused",
        ));
        assert_eq!(
            items
                .iter()
                .map(|item| (item.title.as_str(), item.url.is_some(), item.indent))
                .collect::<Vec<_>>(),
            [
                ("Research", false, 0),
                ("Bookmarks", false, 2),
                ("https://example.org/notes", true, 4)
            ]
        );
        let items = read_clipboard_tabs(
            r#"<a href="https://example.test/?a=1&amp;b=2">A &amp; B</a> https://example.test/?x&amp;y"#,
        );
        assert_eq!(items[0].title, "A & B");
        assert_eq!(
            items[0].url.as_deref(),
            Some("https://example.test/?a=1&b=2")
        );
        assert_eq!(
            items[1].url.as_deref(),
            Some("https://example.test/?x&amp;y")
        );
        // Blank lines are skipped, list bullets leave plain headings, and an
        // empty link label falls back to the normalized URL.
        let items = read_clipboard_tabs("\n- Reading\n\n  [](HTTPS://Example.ORG)\n");
        assert_eq!(
            items
                .iter()
                .map(|item| (item.title.as_str(), item.url.as_deref(), item.indent))
                .collect::<Vec<_>>(),
            [
                ("Reading", None, 0),
                ("https://example.org/", Some("https://example.org/"), 2)
            ]
        );
        let query = read_clipboard_tabs("  archaeology books  ");
        assert_eq!(query[0].title, "archaeology books");
        assert!(query[0].url.is_none());
    }

    #[test]
    fn clipboard_tabs_accept_link_templates_and_preserve_indentation() {
        let text = "https://example.org/root\n  - [One](https://example.org/one)\n  <a href=\"https://example.org/two\">Two</a>\n  invalid\nhttps://example.org/end";
        let items = remove_empty_headings(read_clipboard_tabs(text));
        assert_eq!(
            items
                .iter()
                .map(|item| (&*item.title, item.url.as_deref().unwrap(), item.indent))
                .collect::<Vec<_>>(),
            [
                ("https://example.org/root", "https://example.org/root", 0),
                ("One", "https://example.org/one", 2),
                ("Two", "https://example.org/two", 2),
                ("https://example.org/end", "https://example.org/end", 0),
            ]
        );
        let mut ancestors = vec![(0, 18), (2, 22)];
        trim_ancestors(&mut ancestors, items[2].indent);
        assert_eq!(ancestors, [(0, 18)]);
        trim_ancestors(&mut ancestors, items[3].indent);
        assert!(ancestors.is_empty());
    }
}
