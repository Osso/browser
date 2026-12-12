use super::{
    Destination, Direction, Query, keep_query, matches_text, next_result,
    retain_matches_and_ancestors,
};
#[cfg(feature = "panels")]
use super::{PanelShortcutTarget, named_panel};
#[cfg(feature = "panels")]
use crate::panel_layout::{AuxiliaryPanel, AuxiliaryPanelKind, Panel, PanelLayout};
use crate::prefs::{PrefValue, Prefs};
#[cfg(any(feature = "history", feature = "bookmarks"))]
use crate::settings::SearchShortcut;
use crate::settings::{SearchBarMode, SearchPanelSwitch, SidebarSearchSettings};
use crate::tabs::{Placement, TabTree};
use std::time::Duration;

#[test]
fn filters_folded_tab_trees_without_changing_the_fold() {
    let mut tree = TabTree::new();
    tree.insert(1, 0, Placement::PanelStart);
    tree.insert(2, 0, Placement::LastChildOf(1));
    tree.insert(3, 0, Placement::LastChildOf(1));
    tree.insert(4, 0, Placement::PanelEnd);
    tree.insert(5, 1, Placement::PanelStart);
    tree.fold(1);
    let rows = retain_matches_and_ancestors(
        tree.unfolded_rows(0),
        |row| row.level,
        |row| {
            let (title, url) = match row.id {
                2 => ("Winter", "https://example.test/ORCHARD"),
                3 => ("Unrelated Child", "https://example.test/"),
                4 => ("Orchard Notes", "https://notes.test/"),
                _ => ("Parent", ""),
            };
            matches_text("orchard", title, url)
        },
    );
    let shown = rows.iter().map(|row| row.id).collect::<Vec<_>>();
    assert_eq!(shown, [1, 2, 4]);
    assert_eq!(
        tree.rows(0).iter().map(|row| row.id).collect::<Vec<_>>(),
        [1, 4]
    );
    assert!(tree.rows(0)[0].folded);
}

#[test]
fn retaining_search_ancestors_skips_unrelated_branches_and_preserves_match_visitation() {
    use std::cell::RefCell;

    let visited = RefCell::new(Vec::new());
    let rows = vec![(1, 0), (2, 1), (3, 2), (4, 1), (5, 0), (6, 1)];
    let kept = retain_matches_and_ancestors(
        rows,
        |row| row.1,
        |row| {
            visited.borrow_mut().push(row.0);
            row.0 == 3
        },
    );
    assert_eq!(kept, [(1, 0), (2, 1), (3, 2)]);
    assert_eq!(visited.into_inner(), [6, 5, 4, 3]);
}

#[test]
fn sidebar_text_matching_keeps_unicode_lowercase_expansions_and_word_context() {
    let cases = [
        ("münchen", "MÜNCHEN", "", true),
        ("i\u{307}stanbul", "İSTANBUL", "", true),
        ("istanbul", "İSTANBUL", "", false),
        ("ος", "ΟΣ", "", true),
        ("οσ", "ΟΣ", "", false),
        ("café", "Reference", "https://example.test/CAFÉ", true),
        ("cafÉ", "Reference", "https://example.test/CAFÉ", false),
    ];
    for (needle, title, url, expected) in cases {
        assert_eq!(
            matches_text(needle, title, url),
            expected,
            "{needle:?} in {title:?} or {url:?}"
        );
    }
}

#[test]
fn item_search_matches_a_contiguous_phrase_in_one_field() {
    let Query::Items(needle) = Query::parse(" Orchard WINTER ") else {
        panic!("expected an item query");
    };
    assert!(matches_text(&needle, "Old Orchard Winter Notes", ""));
    assert!(!matches_text(&needle, "Orchard in Winter", ""));
    assert!(!matches_text(
        &needle,
        "Orchard Notes",
        "https://example.test/winter"
    ));
}

#[cfg(feature = "panels")]
#[test]
fn parses_panel_queries_without_filtering_panel_contents() {
    assert_eq!(Query::parse(". yOuT"), Query::Panel("yout".into()));
    let mut layout = PanelLayout::default();
    let id = layout.insert(Panel {
        name: "Reference".into(),
        ..Panel::default()
    });
    layout.reorder(id, 0);
    let archive = layout.save_auxiliary(AuxiliaryPanel {
        name: "Archive".into(),
        ..AuxiliaryPanel::new(AuxiliaryPanelKind::Bookmarks)
    });
    let view = |destination| Some(PanelShortcutTarget::View(destination));
    assert_eq!(named_panel("refer", &layout), view(Destination::Tabs(id)));
    assert_eq!(named_panel("yout", &layout), view(Destination::Tabs(2)));
    #[cfg(feature = "history")]
    assert_eq!(named_panel("hist", &layout), view(Destination::History));
    #[cfg(not(feature = "history"))]
    assert_eq!(named_panel("hist", &layout), None);
    assert_eq!(
        named_panel("arch", &layout),
        Some(PanelShortcutTarget::Auxiliary(
            archive,
            AuxiliaryPanelKind::Bookmarks
        ))
    );
    assert_eq!(named_panel("missing", &layout), None);
    assert_eq!(Query::parse("r"), Query::Empty);
    assert_eq!(Query::parse("猫"), Query::Items("猫".into()));
    assert_eq!(Query::parse("힣"), Query::Items("힣".into()));
}

#[cfg(feature = "panels")]
#[test]
fn panel_search_prefers_the_first_matching_tab_panel_then_auxiliary_panels() {
    let mut layout = PanelLayout::default();
    let first = layout.insert(Panel {
        name: "Research A".into(),
        ..Panel::default()
    });
    let second = layout.insert(Panel {
        name: "Research B".into(),
        ..Panel::default()
    });
    let auxiliary = layout.save_auxiliary(AuxiliaryPanel {
        name: "Research archive".into(),
        ..AuxiliaryPanel::new(AuxiliaryPanelKind::Bookmarks)
    });
    let tab = |id| Some(PanelShortcutTarget::View(Destination::Tabs(id)));
    assert_eq!(named_panel("research", &layout), tab(first));
    layout.reorder(second, first);
    assert_eq!(named_panel("research", &layout), tab(second));
    assert_eq!(
        named_panel("archive", &layout),
        Some(PanelShortcutTarget::Auxiliary(
            auxiliary,
            AuxiliaryPanelKind::Bookmarks
        ))
    );
    assert_eq!(named_panel("", &layout), None);
}

#[test]
fn query_normalization_preserves_utf16_length_and_unicode_whitespace_rules() {
    for (input, expected) in [
        ("  ATLAS\u{2003}", Query::Items("atlas".into())),
        ("  A\u{2003}", Query::Empty),
        ("  猫\u{2003}", Query::Items("猫".into())),
        ("  😀\u{2003}", Query::Items("😀".into())),
        #[cfg(feature = "panels")]
        ("  . \u{2003}", Query::Panel(String::new())),
        #[cfg(not(feature = "panels"))]
        (". work", Query::Items(". work".into())),
    ] {
        assert_eq!(Query::parse(input), expected);
    }
}

#[test]
fn chooses_results_in_display_order_without_wrapping() {
    assert_eq!(next_result(None, 3, Direction::Next), Some(0));
    assert_eq!(next_result(None, 3, Direction::Previous), Some(2));
    assert_eq!(next_result(Some(1), 3, Direction::Next), Some(2));
    assert_eq!(next_result(Some(1), 3, Direction::Previous), Some(0));
    assert_eq!(next_result(Some(2), 3, Direction::Next), None);
    assert_eq!(next_result(Some(0), 3, Direction::Previous), None);
    assert_eq!(next_result(None, 0, Direction::Next), None);
}

#[test]
fn reads_sidebery_defaults_and_changed_search_preferences() {
    let dir = tempfile::tempdir().unwrap();
    let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
    let defaults = SidebarSearchSettings::from_prefs(&prefs);
    assert_eq!(defaults.bar_mode, SearchBarMode::Dynamic);
    assert_eq!(defaults.input_timeout, Duration::from_millis(300));
    assert!(!defaults.keep_on_tab_switch);
    assert!(keep_query(
        defaults.panel_switch,
        Destination::Tabs(0),
        Destination::Tabs(1)
    ));
    assert!(!keep_query(
        defaults.panel_switch,
        Destination::Tabs(0),
        Destination::History
    ));
    #[cfg(feature = "history")]
    assert!(SearchShortcut::parse(prefs.str("search.history_shortcut")).is_none());
    #[cfg(feature = "bookmarks")]
    assert!(SearchShortcut::parse(prefs.str("search.bookmarks_shortcut")).is_none());
    assert!(!prefs.bool("search.menu_trigger"));
    prefs
        .set("search.bar_mode", PrefValue::Str("static".into()))
        .unwrap();
    prefs
        .set("search.panel_switch", PrefValue::Str("any".into()))
        .unwrap();
    prefs
        .set("search.input_timeout", PrefValue::Int(0))
        .unwrap();
    prefs
        .set("search.tab_switch", PrefValue::Bool(true))
        .unwrap();
    let settings = SidebarSearchSettings::from_prefs(&prefs);
    assert_eq!(settings.bar_mode, SearchBarMode::Static);
    assert!(settings.input_timeout.is_zero());
    assert!(settings.keep_on_tab_switch);
    #[cfg(feature = "bookmarks")]
    {
        assert!(keep_query(
            settings.panel_switch,
            Destination::Bookmarks,
            Destination::History
        ));
    }
    assert!(!keep_query(
        SearchPanelSwitch::None,
        Destination::Tabs(0),
        Destination::Tabs(1)
    ));
}
