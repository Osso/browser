use std::collections::HashSet;
use std::fs;
use std::time::Duration;

use chrono::{DateTime, Local, TimeDelta, Utc};

use super::export::{export_base, export_to_downloads};
use super::{Format, Limit, Snapshot, Store, TabKey, interval, select_tabs};
use crate::panel_layout::PanelLayout;
use crate::prefs::{PrefValue, Prefs};
use crate::session::{PanelSession, TabSession, WindowSession};

fn fixture_time() -> DateTime<Utc> {
    "2026-07-15T16:58:48Z".parse().unwrap()
}

fn window() -> WindowSession {
    let tab = |id, parent, title: &str, pinned| TabSession {
        id,
        panel: "tabs".into(),
        parent,
        title: title.into(),
        url: format!("https://example.net/{id}"),
        pinned,
        history: Some("private-profile-history-not-in-snapshots".into()),
        ..TabSession::default()
    };
    WindowSession {
        active_panel: "tabs".into(),
        active_tab: Some(7),
        panels: vec![PanelSession {
            id: "tabs".into(),
            active_tab: Some(7),
            hidden: false,
        }],
        tabs: vec![
            tab(2, None, "Pin", true),
            tab(7, None, "Atlas", false),
            tab(9, Some(7), "Birch", false),
            tab(11, Some(9), "Cedar", false),
        ],
    }
}

fn snapshot(created: DateTime<Utc>) -> Snapshot {
    Snapshot::new(
        created,
        false,
        PanelLayout::default().panels().to_vec(),
        vec![],
        vec![window()],
    )
}

#[test]
fn snapshot_store_export_and_remove_never_replace_session() {
    let directory = tempfile::tempdir().unwrap();
    let session = directory.path().join("session.json");
    let saved = snapshot(fixture_time());
    assert!(saved.export(&session, Format::Json, false).is_err());
    assert!(!session.exists());
    fs::write(&session, b"keep this unrelated session").unwrap();
    let store = Store::beside_session(&session);
    let path = store.write(&saved).unwrap();
    let entry = store.list().unwrap().pop().unwrap();
    assert_eq!(path, entry.path);
    assert_eq!(Store::read(&path).unwrap(), saved);
    let pretty = fs::read_to_string(&path).unwrap();
    let decoded: serde_json::Value = serde_json::from_str(&pretty).unwrap();
    assert_eq!(decoded["windows"][0]["tabs"][0]["pinned"], true);
    assert_eq!(decoded["windows"][0]["tabs"][3]["parent"], 9);
    assert!(!pretty.contains("private-profile-history-not-in-snapshots"));
    assert!(saved.export(&session, Format::Json, false).is_err());
    let exported = directory.path().join("export.json");
    saved.export(&exported, Format::Json, false).unwrap();
    assert_eq!(Store::read(&exported).unwrap(), saved);
    entry.remove().unwrap();
    assert!(store.list().unwrap().is_empty());
    assert_eq!(fs::read(&session).unwrap(), b"keep this unrelated session");
}

#[test]
fn snapshot_retention_keeps_latest_even_if_it_alone_exceeds_the_limit() {
    for (limit, days) in [
        (Limit::Count(2), vec![0, 1]),
        (Limit::Bytes(1), vec![0]),
        (Limit::Age(Duration::from_secs(24 * 3600)), vec![0, 1]),
        (Limit::Unlimited, vec![0, 1, 2]),
    ] {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::beside_session(&directory.path().join("session.json"));
        let now = fixture_time();
        for day in [1, 0, 2] {
            store.write(&snapshot(now - TimeDelta::days(day))).unwrap();
        }
        store.prune(limit, now).unwrap();
        let dates: Vec<_> = store
            .list()
            .unwrap()
            .into_iter()
            .map(|entry| entry.created)
            .collect();
        assert_eq!(
            dates,
            days.into_iter()
                .map(|day| now - TimeDelta::days(day))
                .collect::<Vec<_>>()
        );
    }
}

#[test]
fn snapshot_selection_reparents_to_nearest_selected_ancestor_per_window() {
    let keys = HashSet::from([TabKey(0, 7), TabKey(0, 11), TabKey(1, 11)]);
    let tabs = select_tabs(&[window(), window()], &keys);
    let restored: Vec<_> = tabs
        .iter()
        .map(|tab| (tab.id, tab.title.as_str(), tab.parent))
        .collect();
    assert_eq!(
        restored,
        [
            (1, "Atlas", None),
            (2, "Cedar", Some(1)),
            (3, "Cedar", None)
        ]
    );
}

#[test]
fn automatic_snapshot_export_replaces_files_for_the_same_normalized_path() {
    let directory = tempfile::tempdir().unwrap();
    let mut prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
    prefs
        .set(
            "snapshots.export_path",
            PrefValue::Str(r"Exports\//latest".into()),
        )
        .unwrap();
    prefs
        .set("snapshots.export_type", PrefValue::Str("both".into()))
        .unwrap();
    let downloads = directory.path().join("Downloads");
    let older = snapshot(fixture_time());
    let mut newer = snapshot(fixture_time() + TimeDelta::minutes(1));
    newer.windows[0].tabs[0].title = "Replacement pin".into();
    export_to_downloads(&older, &prefs, &downloads).unwrap();
    export_to_downloads(&newer, &prefs, &downloads).unwrap();
    let json = downloads.join("Exports/latest.json");
    assert_eq!(Store::read(&json).unwrap(), newer);
    assert!(newer.export(&json, Format::Json, false).is_err());
    let markdown = fs::read_to_string(downloads.join("Exports/latest.md")).unwrap();
    assert!(markdown.contains("Replacement pin"));
}

#[test]
fn snapshot_defaults_and_export_keep_calendar_tokens_and_tree_depth() {
    let directory = tempfile::tempdir().unwrap();
    let mut prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
    assert_eq!(interval(&prefs), None);
    assert!(prefs.bool("snapshots.notify"));
    assert!(!prefs.bool("snapshots.auto_export"));
    assert_eq!(prefs.str("snapshots.export_type"), "json");
    assert_eq!(prefs.str("snapshots.limit_unit"), "snap");
    assert_eq!(prefs.int("snapshots.limit"), 0);
    prefs.set("snapshots.interval", PrefValue::Int(2)).unwrap();
    assert_eq!(interval(&prefs), Some(Duration::from_secs(120)));
    let saved = snapshot(fixture_time());
    let date = saved
        .created
        .with_timezone(&Local)
        .format("%Y.%m.%d-%H.%M.%S");
    assert_eq!(
        export_base(&saved, prefs.str("snapshots.export_path")).unwrap(),
        format!("Sidebery/snapshot-{date}")
    );
    assert!(export_base(&saved, "../outside").is_err());
    let flat_headings = saved.markdown(prefs.bool("snapshots.markdown_full_tree"));
    assert!(flat_headings.contains("\n### Tabs\n"));
    assert!(flat_headings.contains("\n    - [Cedar](<https://example.net/11>)\n"));
    assert!(
        saved
            .markdown(true)
            .contains("\n        - [Cedar](<https://example.net/11>)\n")
    );
}
