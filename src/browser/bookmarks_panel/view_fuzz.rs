//! Deterministic randomized checks of the bookmark panel's pure row projections.

use std::collections::HashSet;

use chrono::{Datelike, Local, TimeZone as _, Utc};

use super::scope::{bookmark_months, normalized_bookmark_root};
use super::selection::{BookmarkSelection, all_tree_selection_rows};
use super::view::{VisualRow, recent_visual_rows};
use super::{filtered_bookmark_rows, visible_tree_rows};
use crate::bookmarks::{
    BookmarkFolds, BookmarkId, BookmarkViewKey, Bookmarks, Kind, MENU, Node, OTHER, TOOLBAR,
};

const SEEDS: u64 = 500;
const VIEWS: usize = 4;
const MAX_NODES: usize = 48;
const MISSING: BookmarkId = u64::MAX;
const ROOTS: [BookmarkId; 3] = [TOOLBAR, MENU, OTHER];
const QUERIES: [&str; 8] = [
    "", "Atlas", "NOTES", "ß", "SS", "straße", "url-only", "absent",
];

type Row<'a> = (&'a Node, usize, bool);
type SelectionRows = Vec<(usize, BookmarkId)>;

/// Xorshift64, using the seed mapping of the bookmark and tab tree fuzz tests.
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

    fn coin(&mut self) -> bool {
        self.below(2) == 0
    }
}

struct Fixture {
    tree: Bookmarks,
    folders: Vec<BookmarkId>,
    leaves: Vec<BookmarkId>,
}

impl Fixture {
    fn generate(rng: &mut Rng) -> Self {
        let mut fixture = Self {
            tree: Bookmarks::default(),
            folders: ROOTS.to_vec(),
            leaves: Vec::new(),
        };
        for _ in 0..rng.below(MAX_NODES + 1) {
            fixture.insert_random(rng);
        }
        fixture
    }

    fn insert_random(&mut self, rng: &mut Rng) {
        let parent = self.folders[rng.below(self.folders.len())];
        let kind = [
            Kind::Folder,
            Kind::Bookmark,
            Kind::Bookmark,
            Kind::Separator,
        ][rng.below(4)];
        let titles = [
            "Atlas",
            "Notes",
            "Straße",
            "STRASSE",
            "ß",
            "SS",
            "Unrelated",
        ];
        let title = if kind == Kind::Separator {
            ""
        } else {
            titles[rng.below(titles.len())]
        };
        let url = (kind == Kind::Bookmark).then(|| {
            let paths = ["atlas", "url-only", "ss", "other"];
            format!("https://example.test/{}", paths[rng.below(paths.len())])
        });
        let id = self
            .tree
            .insert(parent, kind, title.into(), url, random_added(rng))
            .unwrap();
        if kind == Kind::Folder {
            self.folders.push(id);
        } else {
            self.leaves.push(id);
        }
    }

    fn configured_root(&self, rng: &mut Rng) -> Option<BookmarkId> {
        match rng.below(7) {
            0 => None,
            1..=3 => Some(ROOTS[rng.below(ROOTS.len())]),
            4 => Some(MISSING),
            5 => Some(self.folders[rng.below(self.folders.len())]),
            _ => Some(
                self.leaves
                    .get(rng.below(self.leaves.len().max(1)))
                    .copied()
                    .unwrap_or(MISSING),
            ),
        }
    }
}

fn random_added(rng: &mut Rng) -> i64 {
    // Midmonth dates stay in the same calendar month in every time zone; repeat
    // timestamps and the documented out-of-range date to exercise ties and groups.
    let dates = [i64::MAX, 0];
    if rng.below(8) == 0 {
        return dates[rng.below(dates.len())];
    }
    Utc.with_ymd_and_hms(
        2024 + rng.below(3) as i32,
        1 + rng.below(4) as u32,
        15,
        12,
        0,
        0,
    )
    .unwrap()
    .timestamp_micros()
}

struct ModelRow<'a> {
    node: &'a Node,
    ancestors: Vec<BookmarkId>,
}

/// Independent recursive model based on parent/sibling relationships, not visit_rows.
fn append_branch<'a>(
    tree: &'a Bookmarks,
    node: &'a Node,
    ancestors: &[BookmarkId],
    rows: &mut Vec<ModelRow<'a>>,
) {
    rows.push(ModelRow {
        node,
        ancestors: ancestors.to_vec(),
    });
    let mut path = ancestors.to_vec();
    path.push(node.id);
    for child in tree.children(node.id) {
        append_branch(tree, child, &path, rows);
    }
}

fn model_rows(tree: &Bookmarks, root: Option<BookmarkId>) -> Vec<ModelRow<'_>> {
    let top = match root {
        Some(id) => tree.children(id),
        None => ROOTS.iter().map(|&id| tree.node(id).unwrap()).collect(),
    };
    let mut rows = Vec::new();
    for node in top {
        append_branch(tree, node, &[], &mut rows);
    }
    rows
}

fn selectable(node: &Node) -> bool {
    node.parent.is_some() && node.kind != Kind::Separator
}

fn check_tree<'a>(
    tree: &'a Bookmarks,
    root: Option<BookmarkId>,
    model: &[ModelRow<'_>],
    folds: &BookmarkFolds,
    view: BookmarkViewKey,
) -> Vec<Row<'a>> {
    let expected: Vec<_> = model
        .iter()
        .filter(|row| row.ancestors.iter().all(|&id| !folds.is_folded(id)))
        .map(|row| (row.node.id, row.ancestors.len(), false))
        .collect();
    let visible = visible_tree_rows(tree, root, view);
    assert_eq!(project(&visible), expected, "visible preorder and depth");
    let all = all_tree_selection_rows(tree, root);
    let expected_all: Vec<_> = model
        .iter()
        .filter(|row| selectable(row.node))
        .map(|row| row.node.id)
        .collect();
    assert_eq!(
        all, expected_all,
        "select all includes folded descendants and excludes fixed roots and separators"
    );
    visible
}

fn project(rows: &[Row<'_>]) -> Vec<(BookmarkId, usize, bool)> {
    rows.iter()
        .map(|&(node, depth, matched)| (node.id, depth, matched))
        .collect()
}

fn text_matches(node: &Node, needle: &str) -> bool {
    // The search contract is lowercase substring matching, not full Unicode case folding.
    node.title.to_lowercase().contains(needle)
        || node
            .url
            .as_deref()
            .unwrap_or("")
            .to_lowercase()
            .contains(needle)
}

fn check_search<'a>(
    tree: &'a Bookmarks,
    root: Option<BookmarkId>,
    model: &[ModelRow<'_>],
    rng: &mut Rng,
) -> Vec<Row<'a>> {
    let needle = QUERIES[rng.below(QUERIES.len())].to_lowercase();
    let direct: HashSet<_> = model
        .iter()
        .filter(|row| selectable(row.node) && text_matches(row.node, &needle))
        .map(|row| row.node.id)
        .collect();
    // Only expand matching folders, as in the search interaction.
    let expanded: HashSet<_> = model
        .iter()
        .filter(|row| row.node.kind == Kind::Folder && direct.contains(&row.node.id) && rng.coin())
        .map(|row| row.node.id)
        .collect();
    let expected = model_search(model, &direct, &expanded);
    let actual = filtered_bookmark_rows(tree, root, &needle, &expanded);
    assert_eq!(
        project(&actual),
        expected,
        "search {needle:?}, expanded {expanded:?}"
    );
    actual
}

fn model_search(
    model: &[ModelRow<'_>],
    direct: &HashSet<BookmarkId>,
    expanded: &HashSet<BookmarkId>,
) -> Vec<(BookmarkId, usize, bool)> {
    let mut matches = HashSet::new();
    let mut ancestors = HashSet::new();
    for row in model {
        let revealed = row.ancestors.iter().any(|id| expanded.contains(id));
        if selectable(row.node) && (direct.contains(&row.node.id) || revealed) {
            matches.insert(row.node.id);
            ancestors.extend(row.ancestors.iter().copied());
        }
    }
    model
        .iter()
        .filter_map(|row| {
            let matched = matches.contains(&row.node.id);
            (matched || ancestors.contains(&row.node.id)).then_some((
                row.node.id,
                row.ancestors.len(),
                matched,
            ))
        })
        .collect()
}

fn check_recent(
    tree: &Bookmarks,
    root: Option<BookmarkId>,
    model: &[ModelRow<'_>],
    rng: &mut Rng,
) -> SelectionRows {
    let mut expected: Vec<_> = model
        .iter()
        .map(|row| row.node)
        .filter(|node| node.kind == Kind::Bookmark)
        .collect();
    expected.sort_by_key(|node| std::cmp::Reverse(node.added));
    let recent = tree.recent(root);
    assert_eq!(recent, expected, "recent links in date order within scope");
    check_month_groups(&recent);
    let rows: Vec<_> = recent.iter().map(|&node| (node, 0, false)).collect();
    check_recent_visual(&rows, rng)
}

fn check_month_groups(recent: &[&Node]) {
    let months = bookmark_months(recent.iter().copied());
    let mut end = 0;
    let mut ids = HashSet::new();
    for month in months {
        assert!(ids.insert(month.id), "duplicate month {}", month.id);
        assert_eq!(
            month.entries.start, end,
            "gap or overlap before month {}",
            month.id
        );
        assert!(!month.entries.is_empty());
        for node in &recent[month.entries.clone()] {
            let expected = Local
                .timestamp_micros(node.added)
                .single()
                .map(|date| date.year() * 12 + date.month0() as i32);
            assert_eq!(
                expected,
                (month.title != "Unknown date").then_some(month.id)
            );
        }
        end = month.entries.end;
    }
    assert_eq!(end, recent.len(), "month counts sum to the number of links");
}

fn check_recent_visual(rows: &[Row<'_>], rng: &mut Rng) -> SelectionRows {
    let months = bookmark_months(rows.iter().map(|row| row.0));
    let open: Vec<_> = months.iter().map(|_| rng.coin()).collect();
    let visual = recent_visual_rows(rows, |_, index| open[index]);
    let mut index = 0;
    let mut selectable = Vec::new();
    for (month, open) in months.iter().zip(open) {
        let VisualRow::Month {
            id,
            title,
            count,
            open: actual_open,
        } = &visual[index]
        else {
            panic!("missing month header at {index}");
        };
        assert_eq!(
            (*id, title, *count, *actual_open),
            (month.id, &month.title, month.entries.len(), open)
        );
        index += 1;
        if !open {
            continue;
        }
        for &(expected, _, _) in &rows[month.entries.clone()] {
            let VisualRow::Entry(node, depth, matched) = visual[index] else {
                panic!("missing recent entry at {index}");
            };
            assert_eq!((node.id, depth, matched), (expected.id, 0, false));
            selectable.push((index, node.id));
            index += 1;
        }
    }
    assert_eq!(index, visual.len());
    selectable
}

fn selection_rows(rows: &[Row<'_>], filtering: bool) -> SelectionRows {
    rows.iter()
        .enumerate()
        .filter_map(|(index, &(node, _, matched))| {
            (selectable(node) && (!filtering || matched)).then_some((index, node.id))
        })
        .collect()
}

fn check_selection(rows: &[(usize, BookmarkId)], all: &[BookmarkId], rng: &mut Rng) {
    let mut selection = BookmarkSelection::default();
    // A previously selected anchor can be hidden by a fold, filter or month header.
    let mut anchor = all.get(rng.below(all.len().max(1))).copied();
    if let Some(id) = anchor {
        selection.toggle(id);
        assert_eq!(selection.ids, HashSet::from([id]));
        selection.toggle(id);
        assert!(selection.ids.is_empty());
    }
    for _ in 0..4 {
        let target = rng.below(rows.len() + 1);
        let Some(&(visual_index, id)) = rows.get(target) else {
            let before = selection.ids.clone();
            assert_eq!(selection.extend(MISSING, rows), None);
            assert_eq!(selection.ids, before);
            continue;
        };
        let start = rows
            .iter()
            .position(|&(_, id)| Some(id) == anchor)
            .unwrap_or(target);
        anchor = Some(rows[start].1);
        let expected: HashSet<_> = rows[start.min(target)..=start.max(target)]
            .iter()
            .map(|row| row.1)
            .collect();
        assert_eq!(selection.extend(id, rows), Some(visual_index));
        assert_eq!(
            selection.ids, expected,
            "range anchor {anchor:?}, target {id}"
        );
    }
}

fn check_view(
    fixture: &Fixture,
    configured: Option<BookmarkId>,
    folds: &BookmarkFolds,
    view: BookmarkViewKey,
    rng: &mut Rng,
) {
    let tree = &fixture.tree;
    let root = normalized_bookmark_root(tree, configured);
    assert_eq!(root, configured.filter(|id| fixture.folders.contains(id)));
    let model = model_rows(tree, root);
    let visible = check_tree(tree, root, &model, folds, view);
    let search = check_search(tree, root, &model, rng);
    let recent = check_recent(tree, root, &model, rng);
    let all: Vec<_> = model
        .iter()
        .filter(|row| selectable(row.node))
        .map(|row| row.node.id)
        .collect();
    for rows in [
        selection_rows(&visible, false),
        selection_rows(&search, true),
        recent,
    ] {
        check_selection(&rows, &all, rng);
    }
}

fn prepare_view_folds(
    fixture: &mut Fixture,
    configured: Option<BookmarkId>,
    key: BookmarkViewKey,
    use_default: bool,
    rng: &mut Rng,
) -> BookmarkFolds {
    let mut folds =
        BookmarkFolds::default_for_root(configured.filter(|id| fixture.folders.contains(id)));
    if use_default {
        return folds;
    }
    for &folder in &fixture.folders {
        if rng.coin() {
            folds.toggle(folder);
        }
    }
    fixture.tree.set_folds(key, folds.clone());
    folds
}

#[test]
fn randomized_bookmark_panel_views_keep_row_invariants() {
    for seed in 1..=SEEDS {
        let mut rng = Rng::new(seed);
        let mut fixture = Fixture::generate(&mut rng);
        for view in 0..VIEWS {
            let configured = fixture.configured_root(&mut rng);
            let key = BookmarkViewKey::Panel(view);
            let folds = prepare_view_folds(&mut fixture, configured, key, view == 0, &mut rng);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                check_view(&fixture, configured, &folds, key, &mut rng);
            }));
            if let Err(panic) = result {
                eprintln!("seed {seed}, view {view}, configured {configured:?}, folds {folds:?}");
                std::panic::resume_unwind(panic);
            }
        }
    }
}
