use std::sync::LazyLock;

use gpui_kit::{Context, Window};
use regex::Regex;
use url::Url;

use super::Browser;
use crate::browser::{GROUP_URL, TabState, tab_lifecycle::ViewLifecycle};
use crate::engine::TabId;
use crate::settings::Settings;
use crate::tabs::{PanelId, Placement, TabPosition};

static LINKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"<a\s+href="(?P<html_url>https?://[^"]+)">(?P<html_title>[^<]*)</a>|\[(?P<md_title>[^\]]*)\]\((?P<md_url>https?://[^)\s]+)\)|(?P<url>https?://[^\s<>]+)"#)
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
        let container = self
            .containers
            .assigned(&url)
            .cloned()
            .or_else(|| self.panel_default_container(target.panel));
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
    let raw = parts
        .name("html_url")
        .or_else(|| parts.name("md_url"))
        .or_else(|| parts.name("url"))?;
    let url = Url::parse(raw.as_str()).ok()?.to_string();
    let label = parts.name("html_title").or_else(|| parts.name("md_title"));
    let title = label
        .map(|value| value.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(&url)
        .to_owned();
    Some(PastedTab {
        url: Some(url),
        title,
        indent,
    })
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
