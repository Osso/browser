use std::cmp::Ordering;
use std::collections::HashMap;

use icu_collator::preferences::CollationNumericOrdering;
use icu_collator::{Collator, CollatorBorrowed, CollatorPreferences};
use icu_locale_core::Locale;
use url::Url;

use super::{Action, Browser, Row};
use crate::browser::tab_menu::GROUP_URL;
use crate::engine::TabId;

#[derive(Clone, Copy)]
pub(in crate::browser) enum SortKey {
    Title,
    Url,
    AccessTime,
}

pub(super) fn sort_submenu(label: &'static str, enabled: bool, tree: bool) -> Row {
    if !enabled {
        return Row::run(label, None);
    }
    Row::submenu(label, sort_rows(tree, true))
}

pub(super) fn combined_sort_submenu(can_sort_tree: bool) -> Row {
    let mut rows = sort_rows(true, can_sort_tree);
    rows.push(Row::Separator);
    rows.extend(sort_rows(false, true));
    Row::submenu("Sort", rows)
}

fn sort_rows(tree: bool, enabled: bool) -> Vec<Row> {
    let directions = [
        ("Title (A–Z)", SortKey::Title, false),
        ("Title (Z–A)", SortKey::Title, true),
        ("URL (A–Z)", SortKey::Url, false),
        ("URL (Z–A)", SortKey::Url, true),
        ("Access time (oldest)", SortKey::AccessTime, false),
        ("Access time (newest)", SortKey::AccessTime, true),
    ];
    directions
        .into_iter()
        .map(|(label, key, reverse)| {
            if tree {
                Row::conditional(
                    format!("Tree: {label}"),
                    enabled,
                    Action::SortTree(key, reverse),
                )
            } else {
                Row::action(label, Action::Sort(key, reverse))
            }
        })
        .collect()
}

impl Browser {
    pub(super) fn sort_tabs(
        &mut self,
        ids: &[TabId],
        key: SortKey,
        reverse: bool,
        recursive: bool,
    ) {
        let collator = match locale_collator(read_collation_locale()) {
            Ok(collator) => collator,
            Err(error) => {
                self.engine_error = Some(format!("initialize tab sorting locale: {error}"));
                return;
            }
        };
        let prefs = self.prefs.borrow();
        let groups_first = prefs.bool("tabs.sort_groups_first");
        let panel_pins = prefs.str("tabs.pinned_position") == "panel";
        drop(prefs);
        let urls = self.sortable_urls(key);
        let compare = |left: TabId, right: TabId| {
            let (a, b) = (&self.tabs[&left], &self.tabs[&right]);
            let groups = group_order(a.url == GROUP_URL, b.url == GROUP_URL, groups_first);
            groups.then_with(|| {
                let order = match key {
                    SortKey::Title => collator.compare(a.display_title(), b.display_title()),
                    SortKey::Url => collator.compare(&urls[&left], &urls[&right]),
                    SortKey::AccessTime => a.accessed.cmp(&b.accessed),
                };
                if reverse { order.reverse() } else { order }
            })
        };
        if recursive {
            self.tree.sort_subtrees(ids, compare);
        } else {
            self.tree.sort_branches(ids, panel_pins, compare);
        }
    }

    fn sortable_urls(&self, key: SortKey) -> HashMap<TabId, String> {
        if !matches!(key, SortKey::Url) {
            return HashMap::new();
        }
        self.tabs
            .iter()
            .map(|(&id, tab)| (id, sortable_url(&tab.url)))
            .collect()
    }
}

fn group_order(left: bool, right: bool, groups_first: bool) -> Ordering {
    if groups_first {
        right.cmp(&left)
    } else {
        Ordering::Equal
    }
}

fn read_collation_locale() -> Option<Locale> {
    ["LC_ALL", "LC_COLLATE", "LANG"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .find(|value| !value.is_empty())
        .and_then(|value| parse_locale(&value))
}

fn parse_locale(value: &str) -> Option<Locale> {
    let base = value.split(['.', '@']).next()?;
    base.replace('_', "-").parse().ok()
}

fn locale_collator(locale: Option<Locale>) -> anyhow::Result<CollatorBorrowed<'static>> {
    let mut preferences = locale.map(CollatorPreferences::from).unwrap_or_default();
    preferences.numeric_ordering = Some(CollationNumericOrdering::True);
    Ok(Collator::try_new(preferences, Default::default())?)
}

fn sortable_url(input: &str) -> String {
    let Ok(url) = Url::parse(input) else {
        return input.to_owned();
    };
    let host = url.host_str().unwrap_or_default();
    let reversed = host.rsplit('.').collect::<Vec<_>>().join(".");
    let authority = url.scheme().len() + "://".len();
    let path = input
        .get(authority..)
        .and_then(|from_host| from_host.find('/'));
    match path {
        Some(index) => reversed + &input[authority + index..],
        None => reversed,
    }
}

#[cfg(test)]
mod tests {
    use std::cmp::Ordering;

    use super::super::{Entry, Row};
    use super::{
        combined_sort_submenu, group_order, locale_collator, parse_locale, sort_submenu,
        sortable_url,
    };
    use crate::tabs::{Placement, TabTree};

    /// Labels with `!` marking rows that run no action.
    fn describe(rows: &[Row]) -> Vec<String> {
        rows.iter()
            .map(|row| match row {
                Row::Item(item) => match &item.entry {
                    Entry::Run(Some(_)) | Entry::Submenu(_) => item.label.to_string(),
                    #[cfg(feature = "containers")]
                    Entry::Run(None) | Entry::Info => format!("{}!", item.label),
                    #[cfg(not(feature = "containers"))]
                    Entry::Run(None) => format!("{}!", item.label),
                },
                Row::Separator => "-".into(),
            })
            .collect()
    }

    #[test]
    fn a_disabled_sort_menu_is_one_inactive_row() {
        assert_eq!(describe(&[sort_submenu("Sort", false, true)]), ["Sort!"]);
        assert_eq!(describe(&[sort_submenu("Sort", true, true)]), ["Sort"]);
    }

    #[test]
    fn combined_sort_menu_lists_tree_then_flat_orders_and_disables_only_tree_rows() {
        let Row::Item(item) = combined_sort_submenu(false) else {
            panic!("sort menu is not an item")
        };
        assert_eq!(item.label.as_ref(), "Sort");
        let Entry::Submenu(menu) = &item.entry else {
            panic!("sort menu is not a submenu")
        };
        let orders = [
            "Title (A–Z)",
            "Title (Z–A)",
            "URL (A–Z)",
            "URL (Z–A)",
            "Access time (oldest)",
            "Access time (newest)",
        ];
        let mut expected: Vec<String> = orders.iter().map(|o| format!("Tree: {o}!")).collect();
        expected.push("-".into());
        expected.extend(orders.iter().map(|o| o.to_string()));
        assert_eq!(describe(&menu.rows), expected);
    }

    #[test]
    fn tree_sort_orders_folded_descendants_numerically_without_moving_other_roots() {
        let panel = 0;
        let mut tree = TabTree::new();
        tree.insert(1, panel, Placement::PanelEnd);
        tree.insert(2, panel, Placement::LastChildOf(1));
        tree.insert(3, panel, Placement::LastChildOf(1));
        tree.insert(4, panel, Placement::LastChildOf(2));
        tree.insert(5, panel, Placement::LastChildOf(2));
        tree.insert(6, panel, Placement::PanelEnd);
        tree.fold(1);
        let labels = [
            "Root 10", "Item 10", "Item 2", "Page 10", "Page 3", "Root 2",
        ];
        let collator = locale_collator(parse_locale("en_US.UTF-8")).unwrap();
        let compare = |a, b| collator.compare(labels[a as usize - 1], labels[b as usize - 1]);
        tree.sort_branches(&[1], false, compare);
        assert_eq!(tree.ordered_ids().collect::<Vec<_>>(), [6, 1, 2, 4, 5, 3]);
        tree.sort_subtrees(&[1], compare);
        assert_eq!(tree.ordered_ids().collect::<Vec<_>>(), [6, 1, 3, 2, 5, 4]);
        assert_eq!(
            tree.rows(panel)
                .iter()
                .map(|row| row.id)
                .collect::<Vec<_>>(),
            [6, 1]
        );
    }

    #[test]
    fn noncontiguous_selection_sorts_together_at_its_first_branch() {
        let mut tree = TabTree::new();
        for root in [10, 20, 30, 40, 50] {
            tree.insert(root, 0, Placement::PanelEnd);
            tree.insert(root + 2, 0, Placement::LastChildOf(root));
            tree.insert(root + 1, 0, Placement::LastChildOf(root));
        }
        tree.fold(40);
        let mut recursive = tree.clone();
        tree.sort_branches(&[40, 20], false, |left, right| right.cmp(&left));
        let roots = |tree: &TabTree| {
            tree.rows(0)
                .into_iter()
                .filter(|row| row.level == 0)
                .map(|row| row.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(roots(&tree), [10, 40, 20, 30, 50]);
        assert_eq!(tree.branch(40), [40, 42, 41]);
        recursive.sort_subtrees(&[40, 20], |left, right| {
            (left % 10, right).cmp(&(right % 10, left))
        });
        assert_eq!(roots(&recursive), [10, 40, 20, 30, 50]);
        assert_eq!(recursive.branch(40), [40, 41, 42]);
        assert_eq!(recursive.branch(30), [30, 32, 31]);
        assert!(recursive.is_folded(40));
    }

    #[test]
    fn sorting_one_panel_pin_leaves_other_panel_pins_alone() {
        let mut tree = TabTree::new();
        for (id, panel) in [(30, 0), (20, 1), (10, 0)] {
            tree.insert(id, panel, Placement::PanelEnd);
            tree.set_pinned(id, true);
        }
        tree.sort_branches(&[30], true, |a, b| a.cmp(&b));
        assert_eq!(tree.pinned(), [10, 30, 20]);
        tree.sort_branches(&[30], false, |a, b| a.cmp(&b));
        assert_eq!(tree.pinned(), [10, 20, 30]);
    }

    #[test]
    fn url_sort_groups_by_reversed_host_then_sorts_paths_numerically() {
        let collator = locale_collator(parse_locale("en_US.UTF-8")).unwrap();
        let mut urls = [
            "https://a.example.org/2",
            "https://b.example.com/10",
            "https://b.example.com/2",
        ];
        urls.sort_by(|a, b| collator.compare(&sortable_url(a), &sortable_url(b)));
        assert_eq!(
            urls,
            [
                "https://b.example.com/2",
                "https://b.example.com/10",
                "https://a.example.org/2"
            ]
        );
        assert_eq!(group_order(true, false, true), Ordering::Less);
        assert_eq!(group_order(true, false, false), Ordering::Equal);
        // A bare host sorts by its reversed labels; non-URLs sort as typed.
        assert_eq!(sortable_url("https://www.example.com"), "com.example.www");
        // A short host keeps the path inside the scheme-length window.
        assert_eq!(sortable_url("https://a.io/x/y"), "io.a/x/y");
        assert_eq!(sortable_url("notes about tabs"), "notes about tabs");
    }

    #[test]
    fn collation_locale_drops_the_encoding_and_modifier() {
        assert_eq!(
            parse_locale("de_DE@euro").map(|locale| locale.to_string()),
            Some("de-DE".into())
        );
        assert_eq!(
            parse_locale("sv_SE.UTF-8").map(|locale| locale.to_string()),
            Some("sv-SE".into())
        );
    }

    #[test]
    fn numeric_collation_uses_the_selected_locale() {
        let collator = locale_collator(parse_locale("sv_SE.UTF-8")).unwrap();
        assert_eq!(collator.compare("Ämne 2", "Ämne 10"), Ordering::Less);
        assert_eq!(collator.compare("Zebra", "Ämne"), Ordering::Less);
    }
}
