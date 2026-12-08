use std::collections::HashSet;
use std::fs;
use std::time::Duration;

use chrono::{DateTime, Local, TimeDelta, TimeZone as _, Utc};
use serde_json::{Value, json};

use super::export::{export_base, export_to_downloads};
use super::{Format, Identity, Limit, Snapshot, Store, TabKey, interval, select_tabs};
use crate::containers::{Container, ContainerColor};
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
    let path = store.write_import(&saved).unwrap();
    let entry = store.list().unwrap().pop().unwrap();
    assert_eq!(path, entry.path);
    assert_eq!(store.read(&path).unwrap(), saved);
    let pretty = fs::read_to_string(&path).unwrap();
    let decoded: serde_json::Value = serde_json::from_str(&pretty).unwrap();
    assert_eq!(decoded["windows"][0]["tabs"][0]["pinned"], true);
    assert_eq!(decoded["windows"][0]["tabs"][3]["parent"], 9);
    assert!(!pretty.contains("private-profile-history-not-in-snapshots"));
    assert!(saved.export(&session, Format::Json, false).is_err());
    let exported = directory.path().join("export.json");
    saved.export(&exported, Format::Json, false).unwrap();
    assert_eq!(store.read(&exported).unwrap(), saved);
    entry.remove().unwrap();
    assert!(store.list().unwrap().is_empty());
    assert_eq!(fs::read(&session).unwrap(), b"keep this unrelated session");
}

#[test]
fn manual_export_rejects_relative_paths_even_when_the_parent_exists() {
    let directory = tempfile::tempdir_in(".").unwrap();
    let relative = std::path::Path::new(directory.path().file_name().unwrap());
    assert!(relative.is_relative());
    let saved = snapshot(fixture_time());
    for (format, name) in [
        (Format::Json, "export.json"),
        (Format::Markdown, "export.md"),
    ] {
        let path = relative.join(name);
        let error = saved.export(&path, format, false).unwrap_err();
        assert_eq!(error.to_string(), "Use an absolute file path");
        assert!(!path.exists());
    }
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
}

#[test]
fn manual_export_collision_preserves_the_destination_without_staging_files() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("export.json");
    fs::write(&path, b"previous export").unwrap();
    let saved = snapshot(fixture_time());

    let error = saved.export(&path, Format::Json, false).unwrap_err();
    assert_eq!(fs::read(&path).unwrap(), b"previous export");
    assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    let cause = error.root_cause().downcast_ref::<std::io::Error>().unwrap();
    assert_eq!(cause.kind(), std::io::ErrorKind::AlreadyExists);
}

#[test]
fn only_the_capturing_store_trusts_local_provenance() {
    let directory = tempfile::tempdir().unwrap();
    let local_session = directory.path().join("local/session.json");
    let foreign_session = directory.path().join("foreign/session.json");
    let saved = snapshot(fixture_time());
    let captured = Store::beside_session(&local_session)
        .write_capture(&saved)
        .unwrap();
    let foreign = Store::beside_session(&foreign_session);
    foreign.write_capture(&saved).unwrap();
    let local = Store::beside_session(&local_session);
    let reopened = local.read(&captured).unwrap();
    assert!(reopened.is_local_capture());
    let foreign_copy = foreign.list().unwrap()[0]
        .path
        .with_file_name(captured.file_name().unwrap());
    fs::copy(&captured, &foreign_copy).unwrap();
    assert!(!foreign.read(&foreign_copy).unwrap().is_local_capture());

    let imported = Store::read_import(&captured).unwrap();
    assert!(!imported.is_local_capture());
    let stored_import = local.write_import(&imported).unwrap();
    assert!(!local.read(&stored_import).unwrap().is_local_capture());

    let exported = directory.path().join("portable.json");
    reopened.export(&exported, Format::Json, false).unwrap();
    assert_eq!(local.read(&exported).unwrap(), saved);
}

#[test]
fn invalid_profile_identity_blocks_capture_without_replacing_the_file() {
    let directory = tempfile::tempdir().unwrap();
    let session = directory.path().join("session.json");
    let identity = directory.path().join("snapshot-profile");
    let store = Store::beside_session(&session);
    let saved = snapshot(fixture_time());
    fs::write(&identity, [0xff, 0xfe]).unwrap();

    let error = store.write_capture(&saved).unwrap_err();
    assert_eq!(error.to_string(), format!("Read {}", identity.display()));
    let cause = error.root_cause().downcast_ref::<std::io::Error>().unwrap();
    assert_eq!(cause.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(fs::read(&identity).unwrap(), [0xff, 0xfe]);
    assert!(store.list().unwrap().is_empty());

    fs::remove_file(&identity).unwrap();
    let path = store.write_capture(&saved).unwrap();
    assert!(store.read(&path).unwrap().is_local_capture());
    assert_eq!(store.list().unwrap().len(), 1);
}

#[test]
fn concurrent_captures_share_one_profile_identity_and_keep_distinct_files() {
    let directory = tempfile::tempdir().unwrap();
    let session = directory.path().join("session.json");
    let start = std::sync::Barrier::new(4);
    let paths = std::thread::scope(|scope| {
        let writers: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    let saved = snapshot(fixture_time());
                    start.wait();
                    Store::beside_session(&session)
                        .write_capture(&saved)
                        .unwrap()
                })
            })
            .collect();
        writers
            .into_iter()
            .map(|writer| writer.join().unwrap())
            .collect::<HashSet<_>>()
    });
    assert_eq!(paths.len(), 4);
    let profile = fs::read_to_string(directory.path().join("snapshot-profile")).unwrap();
    assert!(!profile.is_empty());
    let store = Store::beside_session(&session);
    assert_eq!(
        store
            .list()
            .unwrap()
            .into_iter()
            .map(|entry| entry.path)
            .collect::<HashSet<_>>(),
        paths
    );
    for path in paths {
        let captured = store.read(&path).unwrap();
        assert!(captured.is_local_capture());
        assert_eq!(captured.capture_profile.as_deref(), Some(profile.as_str()));
        assert_eq!(captured.windows, snapshot(fixture_time()).windows);
    }
}

#[test]
fn unsupported_native_snapshot_version_is_rejected_by_both_read_paths() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::beside_session(&directory.path().join("session.json"));
    let saved = snapshot(fixture_time());
    let path = store.write_import(&saved).unwrap();
    let original = fs::read(&path).unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&original).unwrap();
    json["version"] = 2.into();
    let unsupported = serde_json::to_vec(&json).unwrap();
    fs::write(&path, &unsupported).unwrap();
    for error in [
        store.read(&path).unwrap_err(),
        Store::read_import(&path).unwrap_err(),
    ] {
        assert_eq!(
            error.root_cause().to_string(),
            "Unsupported snapshot version 2"
        );
    }
    assert_eq!(fs::read(&path).unwrap(), unsupported);
    fs::write(&path, original).unwrap();
    assert_eq!(store.read(&path).unwrap(), saved);
    assert_eq!(Store::read_import(&path).unwrap(), saved);
}

#[test]
fn snapshot_reads_reject_duplicate_ids_and_children_before_their_parents() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::beside_session(&directory.path().join("session.json"));
    let mut duplicate = snapshot(fixture_time());
    duplicate.windows[0].tabs[1].id = duplicate.windows[0].tabs[0].id;
    let mut out_of_order = snapshot(fixture_time());
    out_of_order.windows[0].tabs.swap(1, 2);

    for (saved, expected) in [
        (duplicate, "Duplicate tab IDs in a snapshot window"),
        (out_of_order, "Snapshot parent must precede its child"),
    ] {
        let path = store.write_import(&saved).unwrap();
        let original = fs::read(&path).unwrap();
        for error in [
            store.read(&path).unwrap_err(),
            Store::read_import(&path).unwrap_err(),
        ] {
            assert_eq!(error.root_cause().to_string(), expected);
        }
        assert_eq!(fs::read(&path).unwrap(), original);
    }
}

#[test]
fn snapshot_reads_reject_duplicate_panel_and_container_ids_and_missing_tab_panels() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::beside_session(&directory.path().join("session.json"));
    let mut duplicate_panel = snapshot(fixture_time());
    duplicate_panel
        .panels
        .push(duplicate_panel.panels[0].clone());
    let mut duplicate_container = snapshot(fixture_time());
    let work = Container {
        id: "work".into(),
        name: "Work".into(),
        ..Container::draft()
    };
    duplicate_container.containers = vec![Identity::from(&work), Identity::from(&work)];
    let mut duplicate_window_panel = snapshot(fixture_time());
    duplicate_window_panel.windows[0]
        .panels
        .push(window().panels[0].clone());
    let mut missing_tab_panel = snapshot(fixture_time());
    missing_tab_panel.windows[0].tabs[0].panel = "missing".into();

    for (saved, expected) in [
        (duplicate_panel, "Duplicate panel IDs in snapshot"),
        (duplicate_container, "Duplicate container IDs in snapshot"),
        (duplicate_window_panel, "Duplicate panel in saved window"),
        (missing_tab_panel, "Snapshot tab has no saved panel"),
    ] {
        let path = store.write_import(&saved).unwrap();
        for error in [
            store.read(&path).unwrap_err(),
            Store::read_import(&path).unwrap_err(),
        ] {
            assert_eq!(error.root_cause().to_string(), expected);
        }
    }
}

#[test]
fn captured_identity_keeps_display_metadata_but_omits_profile_rules() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::beside_session(&directory.path().join("session.json"));
    let container = Container {
        id: "work".into(),
        name: "Work".into(),
        color: ContainerColor::Orange,
        icon: "briefcase".into(),
        sites: vec!["example.test".into()],
        proxy: Some("http://proxy.example.test:8080".into()),
        user_agent: "Custom agent".into(),
    };
    let mut saved = snapshot(fixture_time());
    saved.containers.push(Identity::from(&container));
    let path = store.write_capture(&saved).unwrap();
    let data: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(
        data["containers"],
        json!([{
            "id":"work", "name":"Work", "color":"orange", "icon":"briefcase"
        }])
    );
    assert_eq!(
        Store::read_import(&path).unwrap().containers,
        saved.containers
    );
}

#[test]
fn reading_saved_and_imported_snapshots_discards_tab_profile_data() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::beside_session(&directory.path().join("session.json"));
    let saved = snapshot(fixture_time());
    let path = store.write_capture(&saved).unwrap();
    let mut json: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    let tab = &mut json["windows"][0]["tabs"][0];
    tab["history"] = "AQID".into();
    tab["favicon_key"] = "ab".repeat(32).into();
    fs::write(&path, serde_json::to_vec(&json).unwrap()).unwrap();

    let local = store.read(&path).unwrap();
    assert!(local.is_local_capture());
    assert_eq!(local.windows, saved.windows);
    let imported = Store::read_import(&path).unwrap();
    assert_eq!(imported, saved);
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
            store
                .write_import(&snapshot(now - TimeDelta::days(day)))
                .unwrap();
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
fn age_retention_handles_backward_clock_changes_and_keeps_the_latest_snapshot() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::beside_session(&directory.path().join("session.json"));
    let now = fixture_time();
    let latest = now + TimeDelta::days(2);
    let write = |created| store.write_import(&snapshot(created)).unwrap();
    let future_path = write(now + TimeDelta::days(1));
    let expired_path = write(now - TimeDelta::days(2));
    let latest_path = write(latest);
    let recent_path = write(now - TimeDelta::hours(12));
    let limit = Limit::Age(Duration::from_secs(24 * 3600));

    store.prune(limit, now).unwrap();
    let remaining_paths = || {
        store
            .list()
            .unwrap()
            .into_iter()
            .map(|entry| entry.path)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        remaining_paths(),
        [
            latest_path.clone(),
            future_path.clone(),
            recent_path.clone()
        ]
    );
    assert!(!expired_path.exists());

    store.prune(limit, now + TimeDelta::days(4)).unwrap();
    assert_eq!(remaining_paths(), std::slice::from_ref(&latest_path));
    assert_eq!(store.read(&latest_path).unwrap(), snapshot(latest));
    assert!(!future_path.exists());
    assert!(!recent_path.exists());
}

#[test]
fn snapshot_store_distinguishes_missing_storage_from_a_non_directory() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::beside_session(&directory.path().join("session.json"));
    let storage = directory.path().join("snapshots");
    let now = fixture_time();
    assert!(store.list().unwrap().is_empty());
    store.prune(Limit::Count(1), now).unwrap();
    assert!(!storage.exists());

    fs::write(&storage, b"unrelated file").unwrap();
    for error in [
        store.list().err().unwrap(),
        store.prune(Limit::Count(1), now).unwrap_err(),
    ] {
        assert_eq!(error.to_string(), format!("List {}", storage.display()));
        let cause = error.root_cause().downcast_ref::<std::io::Error>().unwrap();
        assert_eq!(cause.kind(), std::io::ErrorKind::NotADirectory);
    }
    // Unlimited retention never needs to list the storage.
    store.prune(Limit::Unlimited, now).unwrap();
    assert_eq!(fs::read(&storage).unwrap(), b"unrelated file");

    fs::remove_file(storage).unwrap();
    let path = store.write_import(&snapshot(now)).unwrap();
    assert_eq!(store.list().unwrap()[0].path, path);
}

#[test]
fn retention_ignores_unrelated_files_and_snapshot_named_directories() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::beside_session(&directory.path().join("session.json"));
    let now = fixture_time();
    let older = store
        .write_import(&snapshot(now - TimeDelta::days(1)))
        .unwrap();
    let latest = store.write_import(&snapshot(now)).unwrap();
    let storage = latest.parent().unwrap();
    let unrelated = storage.join("notes.json");
    let invalid = storage.join("snapshot-not-a-timestamp-id.json");
    let stamp = now.timestamp_nanos_opt().unwrap();
    // A date-named file with another extension, or a short numeric key, is not a snapshot.
    let other_extension = storage.join(format!("snapshot-{stamp}-notes.txt"));
    let short_key = storage.join("snapshot-12-short.json");
    let short_negative_key = storage.join("snapshot--12-short.json");
    let fake = storage.join(format!(
        "snapshot-{}-directory.json",
        now.timestamp_nanos_opt().unwrap()
    ));
    fs::write(&unrelated, b"unrelated notes").unwrap();
    fs::write(&invalid, b"not a snapshot").unwrap();
    fs::write(&other_extension, b"notes").unwrap();
    fs::write(&short_key, b"short").unwrap();
    fs::write(&short_negative_key, b"short").unwrap();
    fs::create_dir(&fake).unwrap();
    let entries = store.list().unwrap();
    assert_eq!(
        entries.iter().map(|entry| &entry.path).collect::<Vec<_>>(),
        [&latest, &older]
    );
    let total = entries.iter().map(|entry| entry.size).sum();
    store.prune(Limit::Bytes(total), now).unwrap();
    assert!(latest.is_file());
    assert!(older.is_file());
    store.prune(Limit::Count(1), now).unwrap();
    assert!(latest.is_file());
    assert!(!older.exists());
    assert_eq!(fs::read(unrelated).unwrap(), b"unrelated notes");
    assert_eq!(fs::read(invalid).unwrap(), b"not a snapshot");
    assert!(other_extension.is_file() && short_key.is_file() && short_negative_key.is_file());
    assert!(fake.is_dir());
}

#[test]
fn snapshots_with_the_same_date_list_in_descending_name_order() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::beside_session(&directory.path().join("session.json"));
    let now = fixture_time();
    let stamp = now.timestamp_nanos_opt().unwrap();
    let mut written: Vec<_> = (0..8)
        .map(|_| store.write_import(&snapshot(now)).unwrap())
        .collect();
    for path in &written {
        let name = path.file_name().unwrap().to_str().unwrap();
        let suffix = name.strip_prefix(&format!("snapshot-{stamp}-")).unwrap();
        assert!(!suffix.starts_with('.'), "{name}");
    }
    written.sort_unstable_by(|left, right| right.cmp(left));
    let listed: Vec<_> = store
        .list()
        .unwrap()
        .into_iter()
        .map(|entry| entry.path)
        .collect();
    assert_eq!(listed, written);
}

#[test]
fn snapshot_retention_keeps_the_first_listed_snapshot_when_dates_tie() {
    for limit in [Limit::Count(1), Limit::Bytes(1)] {
        let directory = tempfile::tempdir().unwrap();
        let store = Store::beside_session(&directory.path().join("session.json"));
        let now = fixture_time();
        let first = snapshot(now);
        let mut second = snapshot(now);
        second.windows[0].tabs[1].title = "Updated Atlas".into();
        let first_path = store.write_import(&first).unwrap();
        let second_path = store.write_import(&second).unwrap();
        assert_ne!(first_path, second_path);
        let entries = store.list().unwrap();
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().all(|entry| entry.created == now));
        let kept = &entries[0].path;
        let removed = &entries[1].path;
        let original = fs::read(kept).unwrap();
        assert_eq!(store.list().unwrap()[0].path, *kept);

        store.prune(limit, now).unwrap();
        assert_eq!(store.list().unwrap().len(), 1);
        assert_eq!(fs::read(kept).unwrap(), original);
        assert!(!removed.exists());
    }
}

#[test]
fn snapshots_before_the_unix_epoch_are_listed_and_pruned_by_date() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::beside_session(&directory.path().join("session.json"));
    let oldest = "1930-01-01T00:00:00Z".parse().unwrap();
    let older = "1969-12-30T00:00:00Z".parse().unwrap();
    let latest = "1970-01-01T00:00:00Z".parse().unwrap();
    let write = |created| store.write_import(&snapshot(created)).unwrap();
    let older_path = write(older);
    let latest_path = write(latest);
    let oldest_path = write(oldest);
    let saved_dates = || {
        store
            .list()
            .unwrap()
            .into_iter()
            .map(|entry| entry.created)
            .collect::<Vec<_>>()
    };

    assert_eq!(saved_dates(), [latest, older, oldest]);
    assert_eq!(store.read(&older_path).unwrap().created, older);
    store.prune(Limit::Count(2), latest).unwrap();
    assert_eq!(saved_dates(), [latest, older]);
    assert!(latest_path.is_file());
    assert!(older_path.is_file());
    assert!(!oldest_path.exists());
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
fn snapshot_selection_links_groups_only_to_selected_pins_in_their_window() {
    let mut saved = window();
    let saved_pin = 42;
    saved.tabs[0].id = saved_pin;
    saved.tabs[1].linked_pin = Some(saved_pin);
    let selected = HashSet::from([
        TabKey(0, 7),
        TabKey(1, saved_pin),
        TabKey(1, 7),
        TabKey(2, 7),
    ]);
    let tabs = select_tabs(&[saved.clone(), saved.clone(), saved], &selected);
    let restored: Vec<_> = tabs
        .iter()
        .map(|tab| (tab.id, tab.title.as_str(), tab.pinned, tab.linked_pin))
        .collect();
    assert_eq!(
        restored,
        [
            (1, "Atlas", false, None),
            (2, "Pin", true, None),
            (3, "Atlas", false, Some(2)),
            (4, "Atlas", false, None),
        ]
    );
}

#[test]
fn import_a_sidebery_snapshot_with_scoped_pins_and_a_folded_tree() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sidebery.json");
    fs::write(&path, r##"{
      "id": "m3export", "time": 1770000000000,
      "containers": {"firefox-container-7": {"id":"firefox-container-7", "name":"Work", "color":"blue", "icon":"briefcase", "proxified":false}},
      "sidebar": {"nav":["research", "history", "add_tp", "work"], "panels":{
        "research":{"type":2, "id":"research", "name":"Research", "color":"purple", "iconSVG":"icon_book"},
        "history":{"type":4, "id":"history", "name":"History", "color":"toolbar"},
        "work":{"type":2, "id":"work", "name":"Work tabs", "color":"blue", "newTabCtx":"firefox-container-7"}
      }},
      "tabs": [[
        [{"title":"Global", "url":"https://example.net/global", "panelId":-1, "pinned":true},
         {"title":"Local", "url":"https://example.net/local", "panelId":"work", "pinned":true}],
        [{"title":"Reading", "url":"moz-extension://ext/sidebery/group.html#reading", "panelId":"research", "folded":true},
         {"title":"Draft", "url":"https://example.net/draft", "panelId":"research", "containerId":"firefox-container-7", "lvl":1, "customTitle":"Notes", "customColor":"purple"}],
        [{"title":"Work", "url":"https://example.net/work", "panelId":"work"}]
      ], [[{"title":"Private note", "url":"https://example.net/note", "panelId":"research", "priv":true}]]]
    }"##).unwrap();
    let snapshot = Store::read_import(&path).unwrap();
    assert_eq!(
        snapshot
            .panels
            .iter()
            .map(|panel| panel.name.as_str())
            .collect::<Vec<_>>(),
        ["Research", "Work tabs"]
    );
    assert!(snapshot.private_windows.contains(&1));
    let tabs = &snapshot.windows[0].tabs;
    assert!(tabs[0].pinned && tabs[1].pinned);
    assert_ne!(tabs[0].panel, tabs[1].panel);
    assert_eq!(tabs[1].panel, tabs[4].panel);
    assert!(tabs[2].folded);
    assert_eq!(tabs[2].url, "about:group");
    assert_eq!(tabs[3].parent, Some(tabs[2].id));
    assert_eq!(tabs[3].custom_title.as_deref(), Some("Notes"));
    const SIDEBERY_PURPLE: u32 = 0xaf51f5;
    assert_eq!(tabs[3].color, Some(SIDEBERY_PURPLE));
    assert_eq!(tabs[3].container.as_deref(), Some("firefox-container-7"));
    assert_eq!(snapshot.containers[0].draft().name, "Work");
    let markdown = snapshot.markdown(false);
    assert!(markdown.contains("### Global pinned tabs\n- 📌 [Global]"));
    assert!(markdown.contains("### Work tabs\n- 📌 [Local]"));
    assert_eq!(markdown.matches("[Global]").count(), 1);
    let store = Store::beside_session(&directory.path().join("session.json"));
    assert_eq!(
        store.read(&store.write_import(&snapshot).unwrap()).unwrap(),
        snapshot
    );
}

fn sidebery_fixture(tabs: Value) -> Value {
    json!({
        "id": 123, "time": 1770000000000_i64,
        "containers": {}, "sidebar": {"nav": [], "panels": {}},
        "tabs": [[tabs]]
    })
}

fn import_sidebery(input: &Value) -> anyhow::Result<Snapshot> {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("sidebery.json");
    fs::write(&path, serde_json::to_vec(input).unwrap()).unwrap();
    Store::read_import(&path)
}

#[test]
fn sidebery_import_without_tab_panels_preserves_tabs_in_default_panel() {
    let mut input = sidebery_fixture(json!([
        {"title":"Pin", "url":"https://example.test/pin", "panelId":"global_pinned", "pinned":true},
        {"title":"Unknown", "url":"https://example.test/a", "panelId":42, "lvl":8},
        {"title":"Child", "url":"https://example.test/b", "panelId":42, "lvl":1}
    ]));
    input["sidebar"] = json!({"nav": ["history", "missing"], "panels": {
        "history": {"type":4, "name":"History", "color":"toolbar"}
    }});
    let saved = import_sidebery(&input).unwrap();
    assert_eq!(saved.panels, [crate::panel_layout::Panel::default()]);
    let window = &saved.windows[0];
    assert_eq!(window.active_panel, "tabs");
    assert_eq!(window.active_tab, Some(1));
    assert_eq!(window.panels.len(), 1);
    assert_eq!(window.panels[0].id, "tabs");
    assert_eq!(saved.global_pins, [TabKey(0, 1)].into());
    let tabs: Vec<_> = window
        .tabs
        .iter()
        .map(|tab| (tab.title.as_str(), tab.panel.as_str(), tab.parent))
        .collect();
    assert_eq!(
        tabs,
        [
            ("Pin", "tabs", None),
            ("Unknown", "tabs", None),
            ("Child", "tabs", Some(2))
        ]
    );
}

#[test]
fn sidebery_import_maps_panel_icons_and_panel_flags() {
    use crate::panel_layout::PanelIcon;
    let mut input = sidebery_fixture(json!([
        {"title":"Tab", "url":"https://example.test/", "panelId":"outline"}
    ]));
    input["sidebar"] = json!({"nav": ["outline", "filled", "person"], "panels": {
        "outline": {"type":2, "name":"Outline", "color":"blue", "iconSVG":"icon_circle", "lockedPanel":true},
        "filled": {"type":2, "name":"Filled", "color":"blue", "iconSVG":"circle", "skipOnSwitching":true},
        "person": {"type":2, "name":"Person", "color":"blue", "iconSVG":"icon_man", "noEmpty":true}
    }});
    let saved = import_sidebery(&input).unwrap();
    assert!(saved.sidebery_import);
    let panels: Vec<_> = saved
        .panels
        .iter()
        .map(|panel| {
            (
                panel.icon,
                panel.locked_panel,
                panel.skip_on_switching,
                panel.no_empty,
            )
        })
        .collect();
    assert_eq!(
        panels,
        [
            (PanelIcon::CircleOutline, true, false, false),
            (PanelIcon::Circle, false, true, false),
            (PanelIcon::Person, false, false, true),
        ]
    );
}

#[test]
fn sidebery_import_starts_each_tab_group_as_a_new_tree() {
    let mut input = sidebery_fixture(json!([]));
    input["tabs"] = json!([[
        [{"title":"Root", "url":"https://example.test/root", "panelId":7},
         {"title":"Child", "url":"https://example.test/child", "panelId":7, "lvl":1}],
        [{"title":"Next group", "url":"https://example.test/sidebery/group.html", "panelId":7, "lvl":1},
         {"title":"Unpinned", "url":"https://example.test/unpinned", "panelId":-1}]
    ]]);
    for id in ["zeta", "alpha", "mid", "beta", "omega", "kappa"] {
        input["containers"][id] = json!({"name":id, "color":"blue", "icon":"briefcase"});
    }
    let saved = import_sidebery(&input).unwrap();
    let tabs: Vec<_> = saved.windows[0]
        .tabs
        .iter()
        .map(|tab| (tab.title.as_str(), tab.parent, tab.url.as_str()))
        .collect();
    assert_eq!(
        tabs,
        [
            ("Root", None, "https://example.test/root"),
            ("Child", Some(1), "https://example.test/child"),
            // Only moz-extension Sidebery pages are placeholders.
            (
                "Next group",
                None,
                "https://example.test/sidebery/group.html"
            ),
            ("Unpinned", None, "https://example.test/unpinned"),
        ]
    );
    assert!(saved.global_pins.is_empty());
    let ids: Vec<_> = saved
        .containers
        .iter()
        .map(|container| container.id.as_str())
        .collect();
    assert_eq!(ids, ["alpha", "beta", "kappa", "mid", "omega", "zeta"]);
}

#[test]
fn sidebery_import_maps_container_colors_and_ignores_builtin_contexts() {
    use ContainerColor::*;
    let mut input = sidebery_fixture(json!([
        {"title":"Default", "url":"https://example.test/d", "panelId":"work", "containerId":"firefox-default", "customColor":"cyan"},
        {"title":"Private", "url":"https://example.test/p", "panelId":"other", "containerId":"firefox-private", "customColor":"gray"},
        {"title":"Work", "url":"https://example.test/w", "panelId":"work", "containerId":"work", "customColor":"unknown"}
    ]));
    input["sidebar"] = json!({"nav": ["work", "other", "work"], "panels": {
        "work": {"type":2,"name":"Work","color":"cyan","newTabCtx":"none","dropTabCtx":"work"},
        "other": {"type":2,"name":"Other","color":"unknown","newTabCtx":"work","dropTabCtx":"firefox-private"}
    }});
    let colors = [
        ("cyan", Turquoise),
        ("turquoise", Turquoise),
        ("green", Green),
        ("yellow", Yellow),
        ("orange", Orange),
        ("red", Red),
        ("pink", Pink),
        ("unknown", Toolbar),
    ];
    for (name, _) in colors {
        input["containers"][name] = json!({"name":name,"color":name,"icon":"briefcase"});
    }
    for id in ["", "none", "firefox-default", "firefox-private"] {
        input["containers"][id] = json!({"name":"Built-in","color":"blue","icon":"fingerprint"});
    }
    input["containers"]["work"] = json!({"name":"Work","color":"green","icon":"briefcase"});
    let saved = import_sidebery(&input).unwrap();
    assert_eq!(saved.containers.len(), 9);
    for (id, expected) in colors.into_iter().chain([("work", Green)]) {
        let identity = saved
            .containers
            .iter()
            .find(|container| container.id == id)
            .unwrap();
        assert_eq!(identity.color, expected, "{id}");
        assert_eq!(identity.icon, "briefcase");
    }
    assert_eq!(saved.panels.len(), 2);
    assert_eq!(saved.panels[0].color, Turquoise);
    assert_eq!(saved.panels[0].default_container, None);
    assert_eq!(saved.panels[0].drop_container.as_deref(), Some("work"));
    assert_eq!(saved.panels[1].color, Toolbar);
    assert_eq!(saved.panels[1].default_container.as_deref(), Some("work"));
    assert_eq!(saved.panels[1].drop_container, None);
    let tabs = &saved.windows[0].tabs;
    assert_eq!(tabs[0].container, None);
    assert_eq!(tabs[0].color, Some(0x00c79a));
    assert_eq!(tabs[1].container, None);
    assert_eq!(tabs[1].color, Some(0x686868));
    assert_eq!(tabs[2].container.as_deref(), Some("work"));
    assert_eq!(tabs[2].color, None);
}

#[test]
fn sidebery_import_decodes_placeholder_formats_without_changing_other_urls() {
    let urls = [
        (
            "moz-extension://ext/sidebery/url.html#_eyJ1cmwiOiJmaWxlOi8vL3RtcC9ub3RlLnR4dCJ9",
            "file:///tmp/note.txt",
        ),
        (
            "moz-extension://ext/sidebery/url.html#%5B%22about%3Aconfig%22%2C%22Settings%22%5D",
            "about:config",
        ),
        (
            "moz-extension://ext/sidebery/url.html#file:///tmp/manual.pdf",
            "file:///tmp/manual.pdf",
        ),
        (
            "moz-extension://ext/other.html#state",
            "moz-extension://ext/other.html#state",
        ),
        ("not an absolute URL", "not an absolute URL"),
    ];
    let tabs = urls
        .iter()
        .map(|(raw, _)| json!({"title":"Saved", "url":raw,"panelId":-1}))
        .collect();
    let saved = import_sidebery(&sidebery_fixture(Value::Array(tabs))).unwrap();
    let actual: Vec<_> = saved.windows[0]
        .tabs
        .iter()
        .map(|tab| tab.url.as_str())
        .collect();
    assert_eq!(actual, urls.map(|(_, expected)| expected));
}

#[test]
fn sidebery_import_rejects_incomplete_snapshot_fields() {
    let valid = sidebery_fixture(json!([
        {"title":"Saved","url":"https://example.test/a","panelId":-1}
    ]));
    for (field, value, expected) in [
        ("id", json!(""), "Sidebery snapshot has no ID"),
        ("time", json!(i64::MAX), "Invalid Sidebery snapshot date"),
        ("tabs", json!([]), "Snapshot has no windows"),
        ("tabs", json!([[]]), "Sidebery snapshot has an empty window"),
        (
            "tabs",
            json!([[[{"title":"Missing URL","panelId":-1}]]]),
            "missing field `url`",
        ),
    ] {
        let mut input = valid.clone();
        input[field] = value;
        let error = import_sidebery(&input).unwrap_err();
        assert_eq!(error.root_cause().to_string(), expected, "{field}");
    }
}

#[test]
fn sidebery_import_preserves_legacy_placeholder_url_fragments() {
    let input = sidebery_fixture(json!([
        {"title":"Manual", "panelId":-1, "url":"moz-extension://ext/sidebery/url.html#file:///tmp/manual.pdf#page=4"}
    ]));
    let saved = import_sidebery(&input).unwrap();
    assert_eq!(
        saved.windows[0].tabs[0].url,
        "file:///tmp/manual.pdf#page=4"
    );
}

#[test]
fn sidebery_import_rejects_empty_placeholder_fragment() {
    let input = sidebery_fixture(json!([
        {"title":"Broken", "panelId":-1, "url":"moz-extension://ext/sidebery/url.html#"}
    ]));
    let error = import_sidebery(&input).unwrap_err();
    assert_eq!(
        error.root_cause().to_string(),
        "Sidebery placeholder has no URL"
    );
}

#[test]
fn sidebery_import_rejects_malformed_placeholders() {
    for (suffix, expected) in [
        ("", "Sidebery placeholder has no URL"),
        ("#_e30=", "missing field `url` at line 1 column 2"),
        ("#%5B", "EOF while parsing a list at line 1 column 1"),
    ] {
        let input = sidebery_fixture(json!([
            {"title":"Broken","panelId":-1,"url":format!("moz-extension://ext/sidebery/url.html{suffix}")}
        ]));
        let error = import_sidebery(&input).unwrap_err();
        assert_eq!(error.root_cause().to_string(), expected, "{suffix}");
    }
}

#[test]
fn markdown_keeps_panel_order_empty_headings_and_global_pins() {
    let mut saved = snapshot(fixture_time());
    let window = &mut saved.windows[0];
    for id in ["empty", "work"] {
        window.panels.push(PanelSession {
            id: id.into(),
            active_tab: None,
            hidden: false,
        });
    }
    let mut work_pin = window.tabs[0].clone();
    work_pin.id = 13;
    work_pin.panel = "work".into();
    work_pin.title = "Work pin".into();
    work_pin.url = "https://example.net/13".into();
    window.tabs.insert(1, work_pin);
    saved.global_pins.insert(TabKey(0, 2));

    let rendered = saved.markdown(true);
    let (_, body) = rendered.split_once('\n').unwrap();
    assert_eq!(
        body,
        concat!(
            "\n- ## Window 1\n",
            "  - ### Global pinned tabs\n",
            "    - 📌 [Pin](<https://example.net/2>)\n",
            "  - ### Tabs\n",
            "    - [Atlas](<https://example.net/7>)\n",
            "      - [Birch](<https://example.net/9>)\n",
            "        - [Cedar](<https://example.net/11>)\n",
            "  - ### empty\n",
            "  - ### work\n",
            "    - 📌 [Work pin](<https://example.net/13>)\n",
        )
    );
    saved.global_pins.clear();
    let rendered = saved.markdown(false);
    assert!(!rendered.contains("### Global pinned tabs"));
    assert!(rendered.contains("### Tabs\n- 📌 [Pin](<https://example.net/2>)\n"));
}

#[test]
fn markdown_escapes_bookmark_labels_and_uses_the_url_for_untitled_tabs() {
    let mut saved = snapshot(fixture_time());
    saved.panels[0].name = "Work [notes]".into();
    let tabs = &mut saved.windows[0].tabs;
    tabs[1].title = "Original title".into();
    tabs[1].custom_title = Some("Draft [A]\\notes\nRevision".into());
    tabs[2].title.clear();
    tabs[2].url = "https://example.test/untitled".into();
    let rendered = saved.markdown(false);
    assert!(rendered.contains(r"### Work \[notes\]"));
    assert!(rendered.contains(r"- [Draft \[A\]\\notes Revision](<https://example.net/7>)"));
    assert!(!rendered.contains("Original title"));
    assert!(
        rendered.contains("- [https://example.test/untitled](<https://example.test/untitled>)")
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
    let store = Store::beside_session(&directory.path().join("session.json"));
    assert_eq!(store.read(&json).unwrap(), newer);
    assert!(newer.export(&json, Format::Json, false).is_err());
    let markdown = fs::read_to_string(downloads.join("Exports/latest.md")).unwrap();
    assert!(markdown.contains("Replacement pin"));

    prefs
        .set("snapshots.export_type", PrefValue::Str("md".into()))
        .unwrap();
    prefs
        .set(
            "snapshots.export_path",
            PrefValue::Str("markdown-only".into()),
        )
        .unwrap();
    export_to_downloads(&newer, &prefs, &downloads).unwrap();
    assert!(downloads.join("markdown-only.md").is_file());
    assert!(!downloads.join("markdown-only.json").exists());
}

#[test]
fn snapshot_interval_preferences_use_hours_and_days() {
    let directory = tempfile::tempdir().unwrap();
    let mut prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
    for (unit, seconds) in [("hr", 7200), ("day", 172800)] {
        prefs
            .set("snapshots.interval_unit", PrefValue::Str(unit.into()))
            .unwrap();
        prefs.set("snapshots.interval", PrefValue::Int(0)).unwrap();
        assert_eq!(interval(&prefs), None);
        prefs.set("snapshots.interval", PrefValue::Int(2)).unwrap();
        assert_eq!(interval(&prefs), Some(Duration::from_secs(seconds)));
    }
}

#[test]
fn snapshot_retention_preferences_select_count_size_age_or_unlimited() {
    let directory = tempfile::tempdir().unwrap();
    let mut prefs = Prefs::load(directory.path().join("prefs.toml")).unwrap();
    for unit in ["snap", "kb", "day"] {
        prefs
            .set("snapshots.limit_unit", PrefValue::Str(unit.into()))
            .unwrap();
        prefs.set("snapshots.limit", PrefValue::Int(0)).unwrap();
        assert!(matches!(Limit::read(&prefs), Limit::Unlimited));
        prefs.set("snapshots.limit", PrefValue::Int(2)).unwrap();
        match (unit, Limit::read(&prefs)) {
            ("snap", Limit::Count(2)) | ("kb", Limit::Bytes(2048)) => {}
            ("day", Limit::Age(age)) => assert_eq!(age, Duration::from_secs(172800)),
            _ => panic!("Incorrect retention limit for {unit}"),
        }
    }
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
    // A template made only of separators must not name a hidden file in Downloads itself.
    let error = export_base(&saved, "/\\/").unwrap_err();
    assert_eq!(error.to_string(), "Export path must stay under Downloads");
    // Like Sidebery, empty segments are dropped, so a leading slash stays under Downloads.
    assert_eq!(
        export_base(&saved, "/Sidebery//nightly\\copy").unwrap(),
        "Sidebery/nightly/copy"
    );
    // "%%" is a literal percent sign; an unknown or trailing token is rejected.
    assert_eq!(export_base(&saved, "100%%-done").unwrap(), "100%-done");
    assert!(export_base(&saved, "bad%q").is_err());
    assert!(export_base(&saved, "trailing%").is_err());
    // Hours use the 24-hour clock in local time.
    let afternoon = Local
        .with_ymd_and_hms(2026, 1, 2, 15, 4, 5)
        .single()
        .unwrap();
    assert_eq!(
        export_base(&snapshot(afternoon.to_utc()), "%Y-%M-%D %h.%m.%s").unwrap(),
        "2026-01-02 15.04.05"
    );
    let flat_headings = saved.markdown(prefs.bool("snapshots.markdown_full_tree"));
    assert!(flat_headings.contains("\n### Tabs\n"));
    assert!(flat_headings.contains("\n    - [Cedar](<https://example.net/11>)\n"));
    assert!(
        saved
            .markdown(true)
            .contains("\n        - [Cedar](<https://example.net/11>)\n")
    );
}

#[test]
fn identity_draft_keeps_name_color_and_icon_but_not_id_or_sites() {
    let saved = Container {
        id: "work".into(),
        name: "Work".into(),
        color: ContainerColor::Orange,
        icon: "briefcase".into(),
        sites: vec!["example.test".into()],
        ..Container::draft()
    };
    let draft = Identity::from(&saved).draft();
    assert_eq!(
        draft,
        Container {
            name: "Work".into(),
            color: ContainerColor::Orange,
            icon: "briefcase".into(),
            ..Container::draft()
        }
    );
}
