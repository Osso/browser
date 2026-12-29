use std::fs;

use anyhow::Result;
use rusqlite::Connection;

use super::{SessionDb, tab_rows};
use crate::session::{PanelSession, SessionFile, TabSession, WindowSession};

fn tab(id: u64, url: &str) -> TabSession {
    TabSession {
        id,
        panel: "tabs".into(),
        url: url.into(),
        title: format!("Title {id}"),
        ..TabSession::default()
    }
}

fn window(tabs: Vec<TabSession>) -> WindowSession {
    WindowSession {
        active_panel: "tabs".into(),
        active_tab: tabs.first().map(|tab| tab.id),
        panels: vec![PanelSession {
            id: "tabs".into(),
            active_tab: tabs.first().map(|tab| tab.id),
            hidden: false,
        }],
        tabs,
    }
}

fn detailed_window() -> WindowSession {
    WindowSession {
        active_panel: "research".into(),
        active_tab: Some(12),
        panels: vec![
            PanelSession {
                id: "tabs".into(),
                active_tab: None,
                hidden: true,
            },
            PanelSession {
                id: "research".into(),
                active_tab: Some(12),
                hidden: false,
            },
        ],
        tabs: vec![
            TabSession {
                pinned: true,
                ..tab(9, "https://example.org/pinned")
            },
            TabSession {
                id: 12,
                panel: "research".into(),
                parent: Some(11),
                pinned: false,
                folded: true,
                keep_loaded: true,
                linked_pin: Some(9),
                container: Some("study".into()),
                custom_title: Some("Read later".into()),
                color: Some(0x00aabb),
                url: "https://example.org/research#notes".into(),
                title: "Research notes".into(),
                favicon_key: Some("a".repeat(64)),
                history: Some("AQID".into()),
                cli_owner: Some("session-a".into()),
                session_storage: Some("[]".into()),
            },
        ],
    }
}

#[test]
fn windows_survive_reopening_with_every_tab_field() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("browser/session.sqlite");
    let saved = vec![
        detailed_window(),
        window(vec![tab(1, "https://example.com/")]),
    ];
    let mut database = SessionDb::open(&path)?;
    assert!(database.windows().is_empty());
    database.write(saved.clone())?;
    drop(database);

    assert_eq!(SessionDb::open(&path)?.windows(), saved);
    Ok(())
}

#[test]
fn a_database_without_later_columns_keeps_its_tabs_and_version() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("session.sqlite");
    let mut saved = window(vec![tab(1, "https://example.org/")]);
    SessionDb::open(&path)?.write(vec![saved.clone()])?;
    Connection::open(&path)?.execute_batch(
        "ALTER TABLE tabs DROP COLUMN cli_owner; ALTER TABLE tabs DROP COLUMN session_storage",
    )?;

    let mut database = SessionDb::open(&path)?;
    assert_eq!(database.windows(), [saved.clone()]);
    saved.tabs[0].cli_owner = Some("session-a".into());
    saved.tabs[0].session_storage = Some("[]".into());
    database.write(vec![saved.clone()])?;
    drop(database);

    assert_eq!(SessionDb::open(&path)?.windows(), [saved]);
    let version: i64 =
        Connection::open(&path)?.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    assert_eq!(version, 1);
    Ok(())
}

#[test]
fn a_write_changes_only_the_rows_that_differ() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("session.sqlite");
    let mut database = SessionDb::open(&path)?;
    let tabs: Vec<_> = (1..=100)
        .map(|id| tab(id, &format!("https://example.org/{id}")))
        .collect();
    database.write(vec![window(tabs.clone())])?;

    let mut retitled = tabs.clone();
    retitled[40].title = "Renamed".into();
    let before = database.connection.total_changes();
    database.write(vec![window(retitled.clone())])?;
    // The window row and the one retitled tab.
    assert_eq!(database.connection.total_changes() - before, 2);

    let mut reordered = retitled;
    let closed = reordered.remove(98);
    reordered.insert(98, tab(500, "https://example.org/new"));
    reordered.swap(0, 1);
    database.write(vec![window(reordered.clone())])?;
    drop(database);

    let rows = tab_rows(&path)?;
    assert_eq!(rows.len(), 100);
    assert_eq!(rows[0], (0, 2, "https://example.org/2".into()));
    assert_eq!(rows[98], (0, 500, "https://example.org/new".into()));
    assert!(rows.iter().all(|row| row.1 != closed.id));
    assert_eq!(SessionDb::open(&path)?.windows(), [window(reordered)]);
    Ok(())
}

#[test]
fn closing_windows_removes_their_panels_and_tabs() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("session.sqlite");
    let mut database = SessionDb::open(&path)?;
    let first = window(vec![tab(1, "https://example.org/a")]);
    let second = window(vec![tab(1, "https://example.org/b")]);
    database.write(vec![first.clone(), second.clone()])?;
    database.write(vec![second.clone()])?;
    drop(database);

    assert_eq!(SessionDb::open(&path)?.windows(), [second]);
    assert_eq!(tab_rows(&path)?, [(0, 1, "https://example.org/b".into())]);
    let connection = Connection::open(&path)?;
    let panels: i64 = connection.query_row("SELECT count(*) FROM panels", [], |row| row.get(0))?;
    assert_eq!(panels, 1);
    Ok(())
}

#[test]
fn a_legacy_json_session_is_imported_once() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("session.sqlite");
    let json = directory.path().join("session.json");
    let legacy = vec![detailed_window()];
    fs::write(
        &json,
        serde_json::to_vec(&SessionFile {
            windows: legacy.clone(),
        })?,
    )?;

    assert_eq!(SessionDb::open(&path)?.windows(), legacy);
    assert!(!json.exists());
    let imported = directory.path().join("session.json.imported");
    assert_eq!(SessionFile::read(&imported)?.unwrap().windows, legacy);

    fs::write(&json, br#"{"windows":[]}"#)?;
    assert_eq!(SessionDb::open(&path)?.windows(), legacy);
    assert_eq!(fs::read(&json)?, br#"{"windows":[]}"#);
    Ok(())
}

#[test]
fn a_legacy_session_that_cannot_be_renamed_is_restored_and_imported_once() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("session.sqlite");
    let json = directory.path().join("session.json");
    let legacy = vec![detailed_window()];
    let file = SessionFile {
        windows: legacy.clone(),
    };
    fs::write(&json, serde_json::to_vec(&file)?)?;
    fs::create_dir(directory.path().join("session.json.imported"))?;

    assert_eq!(SessionDb::open(&path)?.windows(), legacy);
    SessionDb::open(&path)?.write(vec![window(vec![tab(1, "https://example.org/")])])?;
    assert_eq!(SessionDb::open(&path)?.windows().len(), 1);
    assert_ne!(SessionDb::open(&path)?.windows(), legacy);
    Ok(())
}

#[test]
fn an_unreadable_legacy_session_is_left_unchanged() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("session.sqlite");
    let json = directory.path().join("session.json");
    let truncated = br#"{"windows":[{"active_panel":"tabs""#;
    fs::write(&json, truncated)?;

    assert!(SessionDb::open(&path)?.windows().is_empty());
    assert_eq!(fs::read(&json)?, truncated);
    Ok(())
}

#[test]
fn an_unreadable_database_is_moved_aside_and_never_overwritten() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("session.sqlite");
    let garbage = b"not a database, but someone's only copy".repeat(200);
    fs::write(&path, &garbage)?;

    let mut database = SessionDb::open(&path)?;
    assert!(database.windows().is_empty());
    database.write(vec![window(vec![tab(1, "https://example.org/")])])?;

    let moved: Vec<_> = fs::read_dir(directory.path())?
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .filter(|name| name.starts_with("session.sqlite.corrupt-"))
        .collect();
    assert_eq!(moved.len(), 1, "{moved:?}");
    assert_eq!(fs::read(directory.path().join(&moved[0]))?, garbage);
    Ok(())
}

#[test]
fn a_newer_schema_is_moved_aside_instead_of_rewritten() -> Result<()> {
    let directory = tempfile::tempdir()?;
    let path = directory.path().join("session.sqlite");
    Connection::open(&path)?.execute_batch("CREATE TABLE future (x); PRAGMA user_version = 9;")?;

    assert!(SessionDb::open(&path)?.windows().is_empty());
    let moved = fs::read_dir(directory.path())?
        .map(|entry| entry.unwrap().path())
        .find(|path| {
            let name = path.file_name().unwrap().to_string_lossy();
            name.starts_with("session.sqlite.corrupt-") && !name.ends_with("-wal")
        })
        .expect("moved database");
    let version: i64 =
        Connection::open(moved)?.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    assert_eq!(version, 9);
    Ok(())
}
