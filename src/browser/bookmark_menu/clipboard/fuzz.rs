use std::fmt::Write;
use std::panic::catch_unwind;

use super::parse_bookmark_clipboard;
use crate::bookmarks::{Bookmarks, Kind, OTHER};
use crate::browser::copy_tabs::{CopyValues, URLS, format_selection, named_templates};
use crate::tabs::{Placement, TabTree};

const SEEDS: u64 = 3000;
const ROUND_TRIP_SEEDS: u64 = 512;
const DEEP_NESTING: usize = 512;

struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Self {
        Self(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

const LINES: &[&str] = &[
    "- Research 日本語",
    "- [Café 🚀](https://example.test/one)",
    "[A [nested] title](https://example.test/a(b)c)",
    r"- [A \] bracket](https://example.test/a\)b)",
    "- [](https://example.test/untitled)",
    "[missing closing](https://example.test/path",
    "[bad](https://) [good](https://example.test/)",
    "[blank](about:blank)",
    r#"<a class="note" HREF = "https://example.test/?a=1&amp;b=2" data-id="1">&lt;Café&gt;</a>"#,
    r#"<a href="https://example.test/open">Unclosed"#,
    "<a href='https://example.test/single'>Single quote</a>",
    r#"<a href="">Empty</a> <a href="relative/path">Relative</a>"#,
    "https://example.test/plain https://例え.test/道",
    "mailto:reader@example.test file:///tmp/notes",
    "https:// http://[not-an-ip] ://missing",
    "- odd: text \u{200b}",
    "- ",
    "",
    "\t  ",
];

fn random_clipboard(rng: &mut Rng) -> String {
    let mut text = String::new();
    let mut depth = 0usize;
    for _ in 0..rng.below(25) {
        depth = match rng.below(4) {
            0 => 0,
            1 => depth.saturating_sub(1),
            2 => depth + 1,
            _ => rng.below(9),
        };
        let indent = [" ", "\t", "  ", " \t "][rng.below(4)];
        text.push_str(&indent.repeat(depth));
        text.push_str(LINES[rng.below(LINES.len())]);
        text.push_str(["\n", "\r\n"][rng.below(2)]);
    }
    text
}

fn paste_validated(text: &str, seed: u64) -> Bookmarks {
    let result = catch_unwind(|| {
        let entries = parse_bookmark_clipboard(text);
        let mut tree = Bookmarks::default();
        tree.insert_saved(OTHER, &entries, 37)
            .unwrap_or_else(|error| panic!("invalid pasted entry: {error:#}"));
        tree.validate().expect("invalid pasted tree");
        assert!(
            tree.urls()
                .all(|url| !url.is_empty() && url::Url::parse(url).is_ok())
        );
        tree
    });
    result.unwrap_or_else(|_| panic!("paste failed, seed {seed}, input {text:?}"))
}

#[test]
fn random_paste_produces_valid_bookmarks() {
    for seed in 1..=SEEDS {
        let text = random_clipboard(&mut Rng::new(seed));
        paste_validated(&text, seed);
    }
    let empty = paste_validated("", 0);
    assert!(empty.children(OTHER).is_empty());
}

#[test]
fn deep_paste_keeps_every_folder() {
    let mut text = String::new();
    for depth in 0..DEEP_NESTING {
        writeln!(text, "{}- Folder {depth}", " ".repeat(depth)).unwrap();
    }
    write!(
        text,
        "{}- [Leaf](https://example.test/)",
        " ".repeat(DEEP_NESTING)
    )
    .unwrap();
    let tree = paste_validated(&text, 0);
    let rows = pasted_rows(&tree);
    assert_eq!(rows.len(), DEEP_NESTING + 1);
    for (depth, row) in rows.iter().enumerate() {
        assert_eq!(row.0, depth);
    }
    assert_eq!(rows.last().unwrap().2, "Leaf");
}

struct Tab {
    id: u64,
    depth: usize,
    title: String,
    url: String,
}

fn random_tabs(rng: &mut Rng) -> Vec<Tab> {
    let mut depth = 0;
    (1..=1 + rng.below(18) as u64)
        .map(|id| {
            let tab = Tab {
                id,
                depth,
                title: format!(
                    "{} {id}",
                    ["Title", "日本語", "Café %U", "A & B"][rng.below(4)]
                ),
                url: format!("https://example.test/{id}?q=%20&n={}", rng.below(99)),
            };
            depth = rng.below(depth + 2).min(5);
            tab
        })
        .collect()
}

fn tab_tree(tabs: &[Tab]) -> TabTree {
    let mut tree = TabTree::new();
    let mut ancestors = Vec::new();
    for tab in tabs {
        ancestors.truncate(tab.depth);
        let placement = ancestors
            .last()
            .copied()
            .map_or(Placement::PanelEnd, Placement::LastChildOf);
        tree.insert(tab.id, 0, placement);
        ancestors.push(tab.id);
    }
    tree
}

type Row<'a> = (usize, Kind, &'a str, Option<&'a str>);

fn pasted_rows(tree: &Bookmarks) -> Vec<Row<'_>> {
    let mut rows = Vec::new();
    tree.visit_rows(Some(OTHER), |node, depth, _| {
        rows.push((depth, node.kind, node.title.as_str(), node.url.as_deref()));
        true
    });
    rows
}

// A tab with children becomes a folder containing its own link first.
// The URL-only template has no title field, so it restores URLs as titles.
fn expected_rows(tabs: &[Tab], url_only: bool) -> Vec<Row<'_>> {
    let mut rows = Vec::new();
    for (index, tab) in tabs.iter().enumerate() {
        let title = if url_only { &tab.url } else { &tab.title };
        let is_parent = tabs
            .get(index + 1)
            .is_some_and(|next| next.depth > tab.depth);
        if is_parent {
            rows.push((tab.depth, Kind::Folder, title.as_str(), None));
        }
        let depth = tab.depth + usize::from(is_parent);
        rows.push((
            depth,
            Kind::Bookmark,
            title.as_str(),
            Some(tab.url.as_str()),
        ));
    }
    rows
}

#[test]
fn random_tab_copy_round_trips_through_bookmark_paste() {
    let settings = "Markdown:%B[%CT](%U)\nHTML:%B<a href=\"%U\">%CT</a>";
    let templates: Vec<_> = [URLS]
        .into_iter()
        .chain(named_templates(settings).map(|(_, template)| template))
        .collect();
    for seed in 1..=ROUND_TRIP_SEEDS {
        let mut rng = Rng::new(seed);
        // Delimiters that would require escaping belong to the unrestricted paste fuzz above.
        let tabs = random_tabs(&mut rng);
        let tree = tab_tree(&tabs);
        let ids: Vec<_> = tabs.iter().rev().map(|tab| tab.id).collect();
        let indent = [" ", "  ", "\t", " \t "][rng.below(4)];
        for &template in &templates {
            let text = format_selection(&tree, &ids, template, indent, "- ", |id| {
                let tab = &tabs[id as usize - 1];
                Some(CopyValues {
                    url: &tab.url,
                    title: &tab.title,
                    custom_title: None,
                })
            });
            let pasted = paste_validated(&text, seed);
            assert_eq!(
                pasted_rows(&pasted),
                expected_rows(&tabs, template == URLS),
                "seed {seed}, template {template:?}, input {text:?}"
            );
        }
    }
}
