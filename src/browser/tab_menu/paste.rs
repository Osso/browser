use std::sync::LazyLock;

use gpui_kit::Context;
use regex::Regex;
use url::Url;

use super::Browser;
use crate::browser::{TabState, tab_lifecycle::ViewLifecycle};
use crate::engine::TabId;
use crate::tabs::{PanelId, Placement, TabPosition};

static LINKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"<a\s+href="(?P<html_url>https?://[^"]+)">(?P<html_title>[^<]*)</a>|\[(?P<md_title>[^\]]*)\]\((?P<md_url>https?://[^)\s]+)\)|(?P<url>https?://[^\s<>]+)"#)
        .expect("valid clipboard link expression")
});

struct PastedTab {
    url: String,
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
        cx: &mut Context<Self>,
    ) {
        let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) else {
            return;
        };
        let Some(mut target) = self.paste_target(ids, panel) else {
            return;
        };
        let mut ancestors = Vec::new();
        let pinned = ids
            .last()
            .is_some_and(|&id| panel.is_none() && self.tree.is_pinned(id));
        for item in read_clipboard_tabs(&text) {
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
        let container = self
            .containers
            .assigned(&item.url)
            .cloned()
            .or_else(|| self.panel_default_container(target.panel));
        self.tabs.insert(
            id,
            TabState {
                title: item.title.into(),
                url: item.url,
                container,
                view: ViewLifecycle::Unloaded,
                ..TabState::default()
            },
        );
        id
    }
}

fn trim_ancestors(ancestors: &mut Vec<(usize, TabId)>, indent: usize) {
    while ancestors.last().is_some_and(|&(depth, _)| depth >= indent) {
        ancestors.pop();
    }
}

fn read_clipboard_tabs(text: &str) -> impl Iterator<Item = PastedTab> + '_ {
    text.lines().flat_map(|line| {
        let indent = line.len() - line.trim_start().len();
        LINKS.captures_iter(line).filter_map(move |parts| {
            let url = parts
                .name("html_url")
                .or_else(|| parts.name("md_url"))
                .or_else(|| parts.name("url"))?
                .as_str();
            let url = Url::parse(url).ok()?.to_string();
            let label = parts.name("html_title").or_else(|| parts.name("md_title"));
            let title = label
                .map(|value| value.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(&url)
                .to_owned();
            Some(PastedTab { url, title, indent })
        })
    })
}

#[cfg(test)]
mod tests {
    use super::{read_clipboard_tabs, trim_ancestors};

    #[test]
    fn clipboard_tabs_accept_link_templates_and_preserve_indentation() {
        let text = "https://example.org/root\n  - [One](https://example.org/one)\n  <a href=\"https://example.org/two\">Two</a>\n  invalid\nhttps://example.org/end";
        let items: Vec<_> = read_clipboard_tabs(text).collect();
        assert_eq!(
            items
                .iter()
                .map(|item| (&*item.title, &*item.url, item.indent))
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
