use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use icu_collator::{Collator, CollatorBorrowed, CollatorPreferences};
use icu_locale_core::Locale;

use super::{BookmarkId, Bookmarks, Kind, Node, Sort};

impl Bookmarks {
    pub fn sort_selected(
        &mut self,
        ids: &[BookmarkId],
        expanded: impl Fn(BookmarkId) -> bool,
        by: Sort,
        descending: bool,
    ) -> anyhow::Result<()> {
        let collator = Collator::try_new(read_collation_preferences(), Default::default())?;
        let positions = self.sorted_bookmark_positions(
            ids,
            expanded,
            |left, right| compare_bookmarks(&collator, left, right, by, descending),
            by,
        );
        if positions.is_empty() {
            return Ok(());
        }
        for node in &mut self.nodes {
            if let Some(&index) = positions.get(&node.id) {
                node.index = index;
            }
        }
        Ok(())
    }

    fn sorted_bookmark_positions(
        &self,
        ids: &[BookmarkId],
        expanded: impl Fn(BookmarkId) -> bool,
        compare: impl Fn(&Node, &Node) -> Ordering,
        by: Sort,
    ) -> HashMap<BookmarkId, usize> {
        if ids.is_empty() {
            return HashMap::new();
        }
        let selected = selected_nodes(self, ids);
        if selected.is_empty() {
            return HashMap::new();
        }
        let mut children = self.unordered_child_lists(|_| true);
        let mut groups = selected_groups(selected, expanded, &mut children, by);
        for (&parent, nodes) in &mut groups {
            // A saved tab keeps its own page before those of its children.
            let folder = self.node(parent);
            nodes.retain(|node| !folder.is_some_and(|folder| folder.has_own_page(node)));
        }
        groups.retain(|_, nodes| nodes.len() > 1);
        groups
            .into_iter()
            .flat_map(|(parent, nodes)| {
                let mut siblings = children
                    .remove(&parent)
                    .expect("selected siblings have a parent");
                siblings.sort_by_key(|node| node.index);
                changed_sibling_positions(siblings, nodes, &compare)
            })
            .collect()
    }
}

fn selected_groups<'a>(
    mut todo: Vec<&'a Node>,
    expanded: impl Fn(BookmarkId) -> bool,
    children: &mut HashMap<BookmarkId, Vec<&'a Node>>,
    by: Sort,
) -> HashMap<BookmarkId, Vec<&'a Node>> {
    let mut groups: HashMap<_, Vec<_>> = HashMap::new();
    let mut seen = HashSet::new();
    while let Some(node) = todo.pop() {
        if !seen.insert(node.id) {
            continue;
        }
        if expanded(node.id)
            && let Some(descendants) = children.get_mut(&node.id)
        {
            descendants.sort_by_key(|node| node.index);
            todo.extend(descendants.iter().copied());
        }
        let sortable = node.kind != Kind::Separator && (by != Sort::Url || node.url.is_some());
        if sortable && let Some(parent) = node.parent {
            groups.entry(parent).or_default().push(node);
        }
    }
    groups
}

fn selected_nodes<'a>(tree: &'a Bookmarks, ids: &[BookmarkId]) -> Vec<&'a Node> {
    if let [id] = ids {
        return tree.node(*id).into_iter().collect();
    }
    let mut matches: HashMap<_, _> = ids.iter().map(|&id| (id, None)).collect();
    let mut remaining = matches.len();
    for node in &tree.nodes {
        let Some(matched) = matches.get_mut(&node.id) else {
            continue;
        };
        remaining -= usize::from(matched.replace(node).is_none());
        if remaining == 0 {
            break;
        }
    }
    ids.iter().filter_map(|id| matches[id]).collect()
}

fn changed_sibling_positions<'a>(
    siblings: Vec<&'a Node>,
    mut selected: Vec<&'a Node>,
    compare: impl Fn(&Node, &Node) -> Ordering,
) -> impl Iterator<Item = (BookmarkId, usize)> + 'a {
    let start = selected
        .iter()
        .map(|node| node.index)
        .min()
        .expect("nonempty group");
    // No sibling before the first selection can move.
    let mut included = vec![false; siblings.len() - start];
    for node in &selected {
        included[node.index - start] = true;
    }
    selected.sort_by(|left, right| compare(left, right).then(left.index.cmp(&right.index)));
    let unselected = siblings
        .into_iter()
        .skip(start)
        .filter(move |node| !included[node.index - start]);
    let reordered = selected.into_iter().chain(unselected);
    reordered
        .zip(start..)
        .filter_map(|(node, index)| (node.index != index).then_some((node.id, index)))
}

fn compare_bookmarks(
    collator: &CollatorBorrowed<'_>,
    left: &Node,
    right: &Node,
    by: Sort,
    descending: bool,
) -> Ordering {
    let folders_first = (right.kind == Kind::Folder).cmp(&(left.kind == Kind::Folder));
    folders_first.then_with(|| {
        let (a, b) = if descending {
            (right, left)
        } else {
            (left, right)
        };
        match by {
            Sort::Title => collator.compare(&a.title, &b.title),
            Sort::Url => collator.compare(link_without_scheme(a), link_without_scheme(b)),
            Sort::Added => a.added.cmp(&b.added),
        }
    })
}

fn link_without_scheme(node: &Node) -> &str {
    let url = node.url.as_deref().unwrap_or_default();
    url.split_once("://").map_or(url, |(_, link)| link)
}

fn read_collation_preferences() -> CollatorPreferences {
    let values = ["LC_ALL", "LC_COLLATE", "LANG"]
        .into_iter()
        .filter_map(|key| std::env::var(key).ok());
    collation_locale(values)
        .map(CollatorPreferences::from)
        .unwrap_or_default()
}

/// The first nonempty POSIX locale value, such as `de_DE.UTF-8@euro`, as a BCP 47 locale.
fn collation_locale(values: impl Iterator<Item = String>) -> Option<Locale> {
    let value = values.into_iter().find(|value| !value.is_empty())?;
    value
        .split(['.', '@'])
        .next()?
        .replace('_', "-")
        .parse()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::super::{BookmarkId, Bookmarks, Kind, OTHER, Sort};

    fn ids(tree: &Bookmarks, folder: BookmarkId) -> Vec<BookmarkId> {
        tree.children(folder)
            .into_iter()
            .map(|node| node.id)
            .collect()
    }

    fn link(tree: &mut Bookmarks, parent: BookmarkId, title: &str, url: &str) -> BookmarkId {
        tree.insert(parent, Kind::Bookmark, title.into(), Some(url.into()), 10)
            .unwrap()
    }

    #[test]
    fn selected_siblings_compact_at_first_position_and_only_open_descendants_sort() {
        let mut tree = Bookmarks::default();
        let open = tree
            .insert(OTHER, Kind::Folder, "Open".into(), None, 999)
            .unwrap();
        let zulu = link(&mut tree, OTHER, "Zulu", "https://z.example");
        let separator = tree
            .insert(OTHER, Kind::Separator, String::new(), None, 0)
            .unwrap();
        let alpha = link(&mut tree, OTHER, "Alpha", "http://a.example");
        let closed = tree
            .insert(open, Kind::Folder, "Closed".into(), None, 20)
            .unwrap();
        let open_z = link(&mut tree, open, "Zulu", "https://z.example");
        let open_a = link(&mut tree, open, "Alpha", "http://a.example");
        let closed_z = link(&mut tree, closed, "Zulu", "https://z.example");
        let closed_a = link(&mut tree, closed, "Alpha", "http://a.example");
        tree.sort_selected(
            &[zulu, alpha, open, open_z],
            |id| id == open,
            Sort::Title,
            false,
        )
        .unwrap();
        assert_eq!(ids(&tree, OTHER), [open, alpha, zulu, separator]);
        assert_eq!(ids(&tree, open), [closed, open_a, open_z]);
        assert_eq!(ids(&tree, closed), [closed_z, closed_a]);
    }

    #[test]
    fn a_sorted_saved_tab_keeps_its_own_page_first() {
        let mut tree = Bookmarks::default();
        let zebra = tree
            .insert(OTHER, Kind::Folder, "Zebra".into(), None, 1)
            .unwrap();
        let [page, beta, alpha] = ["Zebra", "Beta", "Alpha"]
            .map(|name| link(&mut tree, zebra, name, &format!("https://{name}.test")));
        tree.sort_selected(&[zebra], |_| true, Sort::Title, false)
            .unwrap();
        assert_eq!(ids(&tree, zebra), [page, alpha, beta]);
        let restored = tree.restore_tabs(&[zebra], true);
        let parents: Vec<_> = restored
            .iter()
            .map(|tab| (tab.title.as_str(), tab.parent, tab.url.is_some()))
            .collect();
        assert_eq!(
            parents,
            [
                ("Zebra", None, true),
                ("Alpha", Some(zebra), true),
                ("Beta", Some(zebra), true)
            ]
        );
    }

    #[test]
    fn partial_sorts_in_separate_folders_keep_independent_positions_after_reload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bookmarks.json");
        let mut tree = Bookmarks::default();
        let [left, right] = ["Left", "Right"].map(|name| {
            tree.insert(OTHER, Kind::Folder, name.into(), None, 1)
                .unwrap()
        });
        let [z, middle, a] =
            ["Z", "Middle", "A"].map(|name| link(&mut tree, left, name, "https://left.test"));
        let [first, y, b] =
            ["First", "Y", "B"].map(|name| link(&mut tree, right, name, "https://right.test"));
        tree.sort_selected(&[y, z, b, a], |_| false, Sort::Title, false)
            .unwrap();
        tree.save(&path).unwrap();
        let tree = Bookmarks::load(&path).unwrap();
        assert_eq!(ids(&tree, left), [a, z, middle]);
        assert_eq!(ids(&tree, right), [first, b, y]);
        assert_eq!(ids(&tree, OTHER), [left, right]);
    }

    #[test]
    fn sorting_visits_expanded_children_in_reverse_display_order_after_reordering() {
        let mut tree = Bookmarks::default();
        let folder = tree
            .insert(OTHER, Kind::Folder, "Folder".into(), None, 1)
            .unwrap();
        let z = link(&mut tree, folder, "Z", "https://z.test");
        let a = link(&mut tree, folder, "A", "https://a.test");
        let middle = link(&mut tree, folder, "M", "https://m.test");
        tree.move_to(middle, super::super::Drop::Before(z)).unwrap();
        let visits = std::cell::RefCell::new(Vec::new());
        tree.sort_selected(
            &[folder],
            |id| {
                visits.borrow_mut().push(id);
                id == folder
            },
            Sort::Title,
            false,
        )
        .unwrap();
        assert_eq!(visits.into_inner(), [folder, a, z, middle]);
        assert_eq!(ids(&tree, folder), [a, middle, z]);
        tree.validate().unwrap();
    }

    #[test]
    fn sorting_without_live_selected_bookmarks_leaves_the_tree_unchanged() {
        let mut tree = Bookmarks::default();
        link(&mut tree, OTHER, "Zulu", "https://z.test");
        link(&mut tree, OTHER, "Alpha", "https://a.test");
        let before = serde_json::to_value(&tree).unwrap();
        for selection in [&[][..], &[999][..], &[999, 998, 999][..]] {
            tree.sort_selected(
                selection,
                |_| panic!("no live selection"),
                Sort::Title,
                false,
            )
            .unwrap();
            assert_eq!(serde_json::to_value(&tree).unwrap(), before);
        }
    }

    #[test]
    fn duplicate_and_missing_selections_preserve_equal_key_order() {
        let mut tree = Bookmarks::default();
        let zulu = link(&mut tree, OTHER, "Zulu", "https://z.test");
        let first = link(&mut tree, OTHER, "Alpha", "https://first.test");
        let untouched = link(&mut tree, OTHER, "Untouched", "https://untouched.test");
        let second = link(&mut tree, OTHER, "Alpha", "https://second.test");
        for selection in [
            &[second, zulu, first, second][..],
            &[second, zulu, 999, first, second][..],
        ] {
            let mut sorted = tree.clone();
            let visits = std::cell::RefCell::new(Vec::new());
            sorted
                .sort_selected(
                    selection,
                    |id| {
                        visits.borrow_mut().push(id);
                        false
                    },
                    Sort::Title,
                    false,
                )
                .unwrap();
            assert_eq!(visits.into_inner(), [second, first, zulu]);
            assert_eq!(ids(&sorted, OTHER), [first, second, zulu, untouched]);
            sorted.validate().unwrap();
        }
    }

    #[test]
    fn partial_sort_preserves_equal_keys_in_current_display_order_after_move() {
        use super::super::Drop;

        let mut tree = Bookmarks::default();
        let first = link(&mut tree, OTHER, "Alpha", "https://first.test");
        let untouched = link(&mut tree, OTHER, "Untouched", "https://untouched.test");
        let second = link(&mut tree, OTHER, "Alpha", "https://second.test");
        let tail = link(&mut tree, OTHER, "Zulu", "https://tail.test");
        tree.move_to(second, Drop::Before(first)).unwrap();
        tree.move_to(untouched, Drop::Before(first)).unwrap();
        assert_eq!(ids(&tree, OTHER), [second, untouched, first, tail]);

        for descending in [false, true] {
            let mut sorted = tree.clone();
            sorted
                .sort_selected(&[first, second], |_| false, Sort::Title, descending)
                .unwrap();
            assert_eq!(ids(&sorted, OTHER), [second, first, untouched, tail]);
            sorted.validate().unwrap();
        }
    }

    #[test]
    fn partial_sort_uses_sibling_indices_after_storage_order_diverges() {
        use super::super::Drop;

        let mut tree = Bookmarks::default();
        let [zulu, alpha, untouched, bravo, tail] = ["Zulu", "Alpha", "Untouched", "Bravo", "Tail"]
            .map(|title| link(&mut tree, OTHER, title, "https://example.test"));
        tree.move_to(bravo, Drop::Before(zulu)).unwrap();
        tree.move_to(untouched, Drop::Before(alpha)).unwrap();
        assert_eq!(ids(&tree, OTHER), [bravo, zulu, untouched, alpha, tail]);
        tree.sort_selected(&[alpha, zulu], |_| false, Sort::Title, false)
            .unwrap();
        assert_eq!(ids(&tree, OTHER), [bravo, alpha, zulu, untouched, tail]);
        tree.validate().unwrap();
    }

    #[test]
    fn link_sort_excludes_folders_and_compares_without_scheme() {
        let mut tree = Bookmarks::default();
        let zulu = link(&mut tree, OTHER, "Zulu", "http://z.example");
        let folder = tree
            .insert(OTHER, Kind::Folder, "Folder".into(), None, 0)
            .unwrap();
        let alpha = link(&mut tree, OTHER, "Alpha", "https://a.example");
        tree.sort_selected(&[OTHER], |id| id == OTHER, Sort::Url, false)
            .unwrap();
        assert_eq!(ids(&tree, OTHER), [alpha, zulu, folder]);
        tree.sort_selected(&[OTHER], |id| id == OTHER, Sort::Url, true)
            .unwrap();
        assert_eq!(ids(&tree, OTHER), [zulu, alpha, folder]);
    }

    #[test]
    fn descending_title_sort_preserves_roots_and_sorts_only_expanded_root_children() {
        use super::super::{MENU, SavedBookmark, TOOLBAR, TabBookmarkDetails};

        let mut tree = Bookmarks::default();
        let toolbar_a = link(&mut tree, TOOLBAR, "Alpha", "https://toolbar-a.test");
        let toolbar_z = link(&mut tree, TOOLBAR, "Zulu", "https://toolbar-z.test");
        let leading_separator = tree
            .insert(OTHER, Kind::Separator, String::new(), None, 0)
            .unwrap();
        let mut saved = SavedBookmark::link("Alpha".into(), "https://alpha.test".into());
        saved.details = Some(TabBookmarkDetails {
            pinned: true,
            container: Some("work".into()),
            ..Default::default()
        });
        tree.insert_saved(OTHER, &[saved], 150).unwrap();
        let alpha = tree.find_url("https://alpha.test").unwrap().id;
        let beta = tree
            .insert(OTHER, Kind::Folder, "Beta".into(), None, 20)
            .unwrap();
        let middle_separator = tree
            .insert(OTHER, Kind::Separator, String::new(), None, 5)
            .unwrap();
        let zulu = link(&mut tree, OTHER, "Zulu", "https://zulu.test");
        let delta = tree
            .insert(OTHER, Kind::Folder, "Delta".into(), None, 30)
            .unwrap();
        let expected_order = [
            leading_separator,
            delta,
            beta,
            zulu,
            alpha,
            middle_separator,
        ];
        let expected_children: Vec<_> = expected_order
            .iter()
            .enumerate()
            .map(|(index, &id)| {
                let mut node = tree.node(id).unwrap().clone();
                node.index = index;
                node
            })
            .collect();

        tree.sort_selected(&[OTHER, MENU, TOOLBAR], |id| id == OTHER, Sort::Title, true)
            .unwrap();

        assert_eq!(ids(&tree, TOOLBAR), [toolbar_a, toolbar_z]);
        assert_eq!(
            tree.children(OTHER)
                .into_iter()
                .cloned()
                .collect::<Vec<_>>(),
            expected_children
        );
        tree.validate().unwrap();
    }

    #[test]
    fn date_sort_keeps_folders_ahead_of_links_in_both_directions() {
        let mut tree = Bookmarks::default();
        let page = link(&mut tree, OTHER, "Page", "https://p.example");
        let newer = tree
            .insert(OTHER, Kind::Folder, "Newer".into(), None, 800)
            .unwrap();
        let older = tree
            .insert(OTHER, Kind::Folder, "Older".into(), None, 200)
            .unwrap();
        tree.sort_selected(&[OTHER], |id| id == OTHER, Sort::Added, false)
            .unwrap();
        assert_eq!(ids(&tree, OTHER), [older, newer, page]);
        tree.sort_selected(&[OTHER], |id| id == OTHER, Sort::Added, true)
            .unwrap();
        assert_eq!(ids(&tree, OTHER), [newer, older, page]);
    }

    #[test]
    fn collation_locale_uses_the_first_nonempty_posix_value() {
        use super::collation_locale;
        let locale = |values: &[&str]| {
            collation_locale(values.iter().map(|value| value.to_string()))
                .map(|locale| locale.to_string())
        };
        assert_eq!(
            locale(&["", "de_DE.UTF-8@euro", "fr_FR"]).as_deref(),
            Some("de-DE")
        );
        assert_eq!(locale(&["sv_SE@collation"]).as_deref(), Some("sv-SE"));
        assert_eq!(locale(&["C.UTF-8", "fr_FR"]), None);
        assert_eq!(locale(&[]), None);
    }
}
