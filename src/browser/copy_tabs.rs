use std::collections::HashSet;

use gpui_kit::{ClipboardItem, Context, Div, InteractiveElement, Stateful};

use super::{
    Browser, CopyTabTemplate0, CopyTabTemplate1, CopyTabTemplate2, CopyTabTemplate3,
    CopyTabTemplate4, CopyTabTitle, CopyTabUrl,
};
use crate::engine::TabId;
use crate::tabs::TabTree;

pub(super) const URLS: &str = "%B%U";
pub(super) const TITLES: &str = "%B%CT";

pub(super) fn named_templates(settings: &str) -> impl Iterator<Item = (&str, &str)> {
    settings.lines().filter_map(|line| {
        let line = line.trim();
        let (index, _) = line
            .rmatch_indices(':')
            .find(|&(index, _)| index > 0 && index + 1 < line.len())?;
        Some((&line[..index], &line[index + 1..]))
    })
}

impl Browser {
    /// Format selected tabs for the tab menu; pass `URLS`, `TITLES`, or a
    /// format from `named_templates`. Does not change the clipboard.
    pub(super) fn format_copy(&self, tabs: &[TabId], template: &str) -> String {
        let prefs = self.prefs.borrow();
        format_selection(
            &self.tree,
            tabs,
            template,
            prefs.str("sidebar.copy_tree_indent"),
            prefs.str("sidebar.copy_multi_bullet"),
            |id| {
                self.tabs.get(&id).map(|tab| CopyValues {
                    url: &tab.url,
                    title: &tab.title,
                    custom_title: tab.custom_title.as_deref(),
                })
            },
        )
    }

    fn copy_active_tab(&self, template: &str, cx: &mut Context<Self>) {
        let text = self.format_copy(&[self.active], template);
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
    }

    fn copy_active_template(&self, index: usize, cx: &mut Context<Self>) {
        let prefs = self.prefs.borrow();
        if let Some((_, template)) = named_templates(prefs.str("sidebar.copy_templates")).nth(index)
        {
            self.copy_active_tab(template, cx);
        }
    }

    pub(super) fn register_copy_actions(
        &self,
        root: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        root.on_action(cx.listener(|this, _: &CopyTabUrl, _, cx| this.copy_active_tab(URLS, cx)))
            .on_action(
                cx.listener(|this, _: &CopyTabTitle, _, cx| this.copy_active_tab(TITLES, cx)),
            )
            .on_action(
                cx.listener(|this, _: &CopyTabTemplate0, _, cx| this.copy_active_template(0, cx)),
            )
            .on_action(
                cx.listener(|this, _: &CopyTabTemplate1, _, cx| this.copy_active_template(1, cx)),
            )
            .on_action(
                cx.listener(|this, _: &CopyTabTemplate2, _, cx| this.copy_active_template(2, cx)),
            )
            .on_action(
                cx.listener(|this, _: &CopyTabTemplate3, _, cx| this.copy_active_template(3, cx)),
            )
            .on_action(
                cx.listener(|this, _: &CopyTabTemplate4, _, cx| this.copy_active_template(4, cx)),
            )
    }
}

pub(in crate::browser) struct CopyValues<'a> {
    pub url: &'a str,
    pub title: &'a str,
    pub custom_title: Option<&'a str>,
}

pub(super) fn format_selection<'a>(
    tree: &TabTree,
    ids: &[TabId],
    template: &str,
    indent: &str,
    multi_bullet: &str,
    values: impl Fn(TabId) -> Option<CopyValues<'a>>,
) -> String {
    match ids {
        [] => String::new(),
        [id] => {
            let row = tree.panel(*id).and_then(|_| values(*id));
            format_copy_rows(
                row.into_iter().map(|value| (0, value)),
                template,
                indent,
                multi_bullet,
            )
        }
        _ => {
            let selected = ids.iter().copied().collect();
            let tabs = copy_rows(tree, &selected, !indent.is_empty(), values);
            format_copy_rows(tabs.into_iter(), template, indent, multi_bullet)
        }
    }
}

pub(in crate::browser) fn format_copy_rows<'a>(
    rows: impl ExactSizeIterator<Item = (usize, CopyValues<'a>)>,
    template: &str,
    indent: &str,
    multi_bullet: &str,
) -> String {
    let bullet = if rows.len() > 1 { multi_bullet } else { "" };
    let mut result = String::new();
    for (index, (depth, values)) in rows.enumerate() {
        if index > 0 {
            result.push('\n');
        }
        for _ in 0..depth {
            result.push_str(indent);
        }
        append_template(&mut result, template, bullet, values);
    }
    result
}

#[derive(Default)]
pub(in crate::browser) struct CopyDepth(Vec<(u64, usize)>);

impl CopyDepth {
    /// Track emitted ancestors in a preorder walk of complete selected branches.
    pub(in crate::browser) fn visit(
        &mut self,
        id: u64,
        parent: Option<u64>,
        emitted: bool,
    ) -> usize {
        while self.0.last().is_some_and(|&(id, _)| Some(id) != parent) {
            self.0.pop();
        }
        let depth = self.0.last().map_or(0, |&(_, depth)| depth);
        self.0.push((id, depth + usize::from(emitted)));
        depth
    }
}

fn copy_rows<'a>(
    tree: &TabTree,
    selected: &HashSet<TabId>,
    indented: bool,
    values: impl Fn(TabId) -> Option<CopyValues<'a>>,
) -> Vec<(usize, CopyValues<'a>)> {
    let mut depths = CopyDepth::default();
    let mut rows = Vec::new();
    let mut remaining = selected.len();
    for node in tree.session_nodes() {
        let value = if selected.contains(&node.id) {
            remaining -= 1;
            values(node.id)
        } else {
            None
        };
        let depth = if indented {
            depths.visit(node.id, node.parent, value.is_some())
        } else {
            0
        };
        if let Some(value) = value {
            rows.push((depth, value));
        }
        if remaining == 0 {
            break;
        }
    }
    rows
}

fn append_template(result: &mut String, mut template: &str, bullet: &str, values: CopyValues<'_>) {
    let tokens = [
        ("CT", values.custom_title.unwrap_or(values.title)),
        ("T", values.title),
        ("U", values.url),
        ("B", bullet),
    ];
    while let Some((prefix, suffix)) = template.split_once('%') {
        result.push_str(prefix);
        template = append_token(result, suffix, &tokens);
    }
    result.push_str(template);
}

fn append_token<'a>(result: &mut String, suffix: &'a str, tokens: &[(&str, &str)]) -> &'a str {
    for (token, value) in tokens {
        if let Some(rest) = suffix.strip_prefix(token) {
            result.push_str(value);
            return rest;
        }
    }
    result.push('%');
    suffix
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use super::{CopyValues, TITLES, URLS, format_copy_rows, format_selection, named_templates};
    use crate::tabs::{Placement, TabTree};

    #[test]
    fn named_template_uses_the_last_colon_with_content_on_both_sides() {
        let settings = "  Site:https://%U  \nTrailing:value:\n:invalid\nNo template:";
        let templates: Vec<_> = named_templates(settings).collect();
        assert_eq!(templates, [("Site:https", "//%U"), ("Trailing", "value:")]);
        let values = CopyValues {
            url: "about:blank",
            title: "Empty",
            custom_title: None,
        };
        assert_eq!(
            format_copy_rows(std::iter::once((0, values)), templates[0].1, "", ""),
            "//about:blank"
        );
    }

    #[test]
    fn copy_template_preserves_literal_percents_next_to_tokens() {
        let rows = || {
            std::iter::once((
                0,
                CopyValues {
                    url: "https://example.test/A%20B",
                    title: "Page %CT",
                    custom_title: Some("Café %T"),
                },
            ))
        };
        assert_eq!(
            format_copy_rows(rows(), "%%CT|%T|%U|%✓|%", "", ""),
            "%Café %T|Page %CT|https://example.test/A%20B|%✓|%"
        );
    }

    #[test]
    fn copy_indentation_counts_only_emitted_ancestors() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        for id in 2..=5 {
            tree.insert(id, 0, Placement::LastChildOf(id - 1));
        }
        tree.insert(6, 1, Placement::PanelEnd);
        tree.set_pinned(6, true);
        tree.fold(1);
        tree.insert(7, 0, Placement::LastChildOf(2));
        tree.insert(8, 1, Placement::PanelEnd);
        tree.insert(9, 1, Placement::PanelEnd);
        let requested = std::cell::RefCell::new(Vec::new());
        let values = |id| {
            requested.borrow_mut().push(id);
            (id != 2).then_some(CopyValues {
                url: "https://example.test/",
                title: match id {
                    1 => "Root",
                    3 => "Child",
                    5 => "Leaf",
                    7 => "Sibling",
                    8 => "Other panel",
                    _ => "Pin",
                },
                custom_title: None,
            })
        };
        let expected = "- Pin\n- Root\n  - Child\n    - Leaf\n  - Sibling\n- Other panel";
        let copy = |tree: &TabTree, ids: &[u64]| {
            assert_eq!(
                format_selection(tree, ids, "%B%T", "  ", "- ", values),
                expected
            );
            assert_eq!(requested.take(), [6, 1, 2, 3, 5, 7, 8]);
        };
        copy(&tree, &[8, 7, 5, 3, 2, 1, 6, 3]);
        tree.set_flat(true);
        copy(&tree, &[8, 7, 5, 3, 2, 1, 6, 99, 3]);
    }

    #[test]
    fn copy_preserves_empty_rows_but_does_not_emit_missing_tabs() {
        let mut tree = TabTree::new();
        for id in 1..=4 {
            tree.insert(id, 0, Placement::PanelEnd);
        }
        let values = |id| {
            (id != 2).then_some(CopyValues {
                url: "https://example.test/",
                title: if id == 3 { "Middle" } else { "" },
                custom_title: None,
            })
        };
        assert_eq!(
            format_selection(&tree, &[4, 2, 1, 3], "%T", "  ", "- ", values),
            "\nMiddle\n"
        );
        assert_eq!(
            format_selection(&tree, &[2, 99], "%B%T", "  ", "- ", values),
            ""
        );
        assert_eq!(
            format_selection(&tree, &[3, 2, 99, 3], "%B%T", "  ", "- ", values),
            "Middle"
        );
    }

    #[test]
    fn copying_one_nested_tab_uses_no_bullet_or_indent() {
        let mut tree = TabTree::new();
        tree.insert(12, 0, Placement::PanelEnd);
        tree.insert(43, 0, Placement::LastChildOf(12));
        tree.fold(12);
        let requested = std::cell::RefCell::new(Vec::new());
        let values = |id| {
            requested.borrow_mut().push(id);
            (id == 43).then_some(CopyValues {
                url: "https://example.test/leaf",
                title: "Leaf",
                custom_title: Some("Custom"),
            })
        };
        let copy = |ids: &[u64]| format_selection(&tree, ids, "%B%CT | %T", "  ", "- ", values);

        assert_eq!(copy(&[43]), "Custom | Leaf");
        assert_eq!(copy(&[12]), "");
        assert_eq!(copy(&[99]), "");
        assert_eq!(copy(&[]), "");
        assert_eq!(*requested.borrow(), [43, 12]);
    }

    #[test]
    fn builtin_copy_formats_use_urls_or_effective_titles() {
        let mut tree = TabTree::new();
        tree.insert(1, 0, Placement::PanelEnd);
        tree.insert(2, 0, Placement::LastChildOf(1));
        let values = |id| {
            Some(if id == 1 {
                CopyValues {
                    url: "https://example.test/root",
                    title: "Root page",
                    custom_title: Some("Reading list"),
                }
            } else {
                CopyValues {
                    url: "https://example.test/child",
                    title: "Child page",
                    custom_title: None,
                }
            })
        };
        assert_eq!(
            format_selection(&tree, &[2, 1], URLS, "  ", "- ", values),
            "- https://example.test/root\n  - https://example.test/child"
        );
        assert_eq!(
            format_selection(&tree, &[2, 1], TITLES, "  ", "- ", values),
            "- Reading list\n  - Child page"
        );
    }

    #[test]
    fn copies_selected_ancestors_in_tree_order_with_literal_values() {
        let mut tree = TabTree::new();
        tree.insert(12, 0, Placement::PanelEnd);
        tree.insert(43, 0, Placement::LastChildOf(12));
        tree.insert(88, 0, Placement::LastChildOf(43));
        let values = |id| {
            Some(match id {
                12 => CopyValues {
                    url: "https://example.com/%20",
                    title: "Root",
                    custom_title: Some("Root %U"),
                },
                _ => CopyValues {
                    url: "https://example.com/child",
                    title: "Child",
                    custom_title: None,
                },
            })
        };
        let settings = "Markdown:%B[%CT](%U)\nTitles:%B%T";
        let (_, template) = named_templates(settings).next().unwrap();
        assert_eq!(
            format_selection(&tree, &[88, 12], template, "  ", "- ", values),
            "- [Root %U](https://example.com/%20)\n  - [Child](https://example.com/child)"
        );
        assert_eq!(
            format_selection(&tree, &[88], TITLES, "  ", "- ", values),
            "Child"
        );
        assert_eq!(
            format_selection(&tree, &[88, 12], template, "", "- ", values),
            "- [Root %U](https://example.com/%20)\n- [Child](https://example.com/child)"
        );
    }
}
