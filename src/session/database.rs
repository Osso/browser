//! Crash-safe SQLite storage for the open windows' tab session.
//!
//! Each write is one WAL transaction that changes only the rows that differ from the last
//! committed state, so an abrupt exit leaves either the previous or the new session.

use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context as _, Result, bail};
use rusqlite::{Connection, Row, Transaction, params};

use super::{PanelSession, SessionFile, TabId, TabSession, WindowSession};

const SCHEMA_VERSION: i64 = 1;

const SCHEMA: &str = "
CREATE TABLE windows (
    position INTEGER PRIMARY KEY,
    active_panel TEXT NOT NULL,
    active_tab INTEGER
);
CREATE TABLE panels (
    window INTEGER NOT NULL,
    position INTEGER NOT NULL,
    id TEXT NOT NULL,
    active_tab INTEGER,
    hidden INTEGER NOT NULL,
    PRIMARY KEY (window, position)
);
CREATE TABLE tabs (
    window INTEGER NOT NULL,
    id INTEGER NOT NULL,
    position INTEGER NOT NULL,
    panel TEXT NOT NULL,
    parent INTEGER,
    pinned INTEGER NOT NULL,
    folded INTEGER NOT NULL,
    keep_loaded INTEGER NOT NULL,
    linked_pin INTEGER,
    container TEXT,
    custom_title TEXT,
    color INTEGER,
    url TEXT NOT NULL,
    title TEXT NOT NULL,
    favicon_key TEXT,
    history TEXT,
    PRIMARY KEY (window, id)
);
";

const TAB_COLUMNS: &str = "id, panel, parent, pinned, folded, keep_loaded, linked_pin, \
    container, custom_title, color, url, title, favicon_key, history, cli_owner, \
    session_storage";

pub struct SessionDb {
    connection: Connection,
    saved: Vec<WindowSession>,
}

impl SessionDb {
    /// Opens the session database, importing `session.json` beside it once. An unreadable
    /// database is moved aside, never overwritten.
    pub fn open(path: &Path) -> Result<Self> {
        let parent = path.parent().context("session path has no parent")?;
        fs::create_dir_all(parent).with_context(|| format!("create {}", parent.display()))?;
        let existed = path.try_exists()?;
        let connection = match open_checked(path) {
            Ok(connection) => connection,
            Err(error) if existed => {
                let moved = quarantine(path)?;
                log::error!(
                    "unreadable browser session moved to {}: {error:#}",
                    moved.display()
                );
                open_checked(path)?
            }
            Err(error) => return Err(error),
        };
        // A failure here, such as a full disk, leaves the readable database in place.
        add_later_columns(&connection)
            .with_context(|| format!("add tab columns to {}", path.display()))?;
        let mut database = Self {
            saved: read_windows(&connection)?,
            connection,
        };
        if !existed {
            database.import_json(&path.with_file_name("session.json"))?;
        }
        Ok(database)
    }

    pub fn windows(&self) -> &[WindowSession] {
        &self.saved
    }

    pub fn write(&mut self, windows: Vec<WindowSession>) -> Result<()> {
        let transaction = self.connection.transaction()?;
        for (index, window) in windows.iter().enumerate() {
            write_window(&transaction, index, window, self.saved.get(index))?;
        }
        remove_windows_from(&transaction, windows.len())?;
        transaction.commit().context("commit browser session")?;
        self.saved = windows;
        Ok(())
    }

    /// Imports the JSON session that earlier versions wrote, then renames it so it cannot be
    /// imported again. An unreadable file is left unchanged.
    fn import_json(&mut self, json: &Path) -> Result<()> {
        let file = match SessionFile::read(json) {
            Ok(Some(file)) => file,
            Ok(None) => return Ok(()),
            Err(error) => {
                log::error!("legacy browser session not imported: {error:#}");
                return Ok(());
            }
        };
        self.write(file.windows)?;
        let imported = json.with_file_name("session.json.imported");
        // The database now has the session, and only a new one imports.
        if let Err(error) = fs::rename(json, &imported) {
            log::error!("rename the imported {}: {error}", json.display());
        }
        Ok(())
    }
}

fn open_checked(path: &Path) -> Result<Connection> {
    let connection = Connection::open(path).with_context(|| format!("open {}", path.display()))?;
    let check = || -> rusqlite::Result<String> {
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "synchronous", "FULL")?;
        connection.query_row("PRAGMA quick_check", [], |row| row.get(0))
    };
    let status = check().with_context(|| format!("check {}", path.display()))?;
    if status != "ok" {
        bail!("check {}: {status}", path.display());
    }
    migrate(&connection).with_context(|| format!("prepare {}", path.display()))?;
    Ok(connection)
}

fn migrate(connection: &Connection) -> Result<()> {
    let version: i64 = connection.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    match version {
        0 => {
            connection.execute_batch(&format!(
                "BEGIN; {SCHEMA} PRAGMA user_version = {SCHEMA_VERSION}; COMMIT;"
            ))?;
            Ok(())
        }
        SCHEMA_VERSION => Ok(()),
        newer => bail!("unsupported session schema version {newer}"),
    }
}

/// Keeps the schema version: releases without these columns can still use the database.
fn add_later_columns(connection: &Connection) -> Result<()> {
    for column in ["cli_owner", "session_storage"] {
        let present: bool = connection.query_row(
            "SELECT EXISTS (SELECT 1 FROM pragma_table_info('tabs') WHERE name = ?1)",
            [column],
            |row| row.get(0),
        )?;
        if !present {
            connection.execute_batch(&format!("ALTER TABLE tabs ADD COLUMN {column} TEXT"))?;
        }
    }
    Ok(())
}

/// Moves the database and its WAL files aside under one timestamped name.
fn quarantine(path: &Path) -> Result<PathBuf> {
    let seconds = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let moved = suffixed(path, &format!(".corrupt-{seconds}"));
    for suffix in ["-wal", "-shm"] {
        let side = suffixed(path, suffix);
        match fs::rename(&side, suffixed(&moved, suffix)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                return Err(error).with_context(|| format!("move aside {}", side.display()));
            }
            _ => {}
        }
    }
    fs::rename(path, &moved).with_context(|| format!("move aside {}", path.display()))?;
    Ok(moved)
}

fn suffixed(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

fn read_windows(connection: &Connection) -> Result<Vec<WindowSession>> {
    let mut statement = connection
        .prepare("SELECT position, active_panel, active_tab FROM windows ORDER BY position")?;
    let rows = statement.query_map([], |row| {
        Ok((row.get::<_, usize>(0)?, row.get(1)?, row.get(2)?))
    })?;
    let mut windows = Vec::new();
    for row in rows {
        let (position, active_panel, active_tab) = row?;
        windows.push(WindowSession {
            active_panel,
            active_tab,
            panels: read_panels(connection, position)?,
            tabs: read_tabs(connection, position)?,
        });
    }
    Ok(windows)
}

fn read_panels(connection: &Connection, window: usize) -> Result<Vec<PanelSession>> {
    let mut statement = connection
        .prepare("SELECT id, active_tab, hidden FROM panels WHERE window = ?1 ORDER BY position")?;
    let panels = statement.query_map([window], |row| {
        Ok(PanelSession {
            id: row.get(0)?,
            active_tab: row.get(1)?,
            hidden: row.get(2)?,
        })
    })?;
    Ok(panels.collect::<rusqlite::Result<_>>()?)
}

fn read_tabs(connection: &Connection, window: usize) -> Result<Vec<TabSession>> {
    let mut statement = connection.prepare(&format!(
        "SELECT {TAB_COLUMNS} FROM tabs WHERE window = ?1 ORDER BY position"
    ))?;
    let tabs = statement.query_map([window], tab_from_row)?;
    Ok(tabs.collect::<rusqlite::Result<_>>()?)
}

fn tab_from_row(row: &Row) -> rusqlite::Result<TabSession> {
    Ok(TabSession {
        id: row.get(0)?,
        panel: row.get(1)?,
        parent: row.get(2)?,
        pinned: row.get(3)?,
        folded: row.get(4)?,
        keep_loaded: row.get(5)?,
        linked_pin: row.get(6)?,
        container: row.get(7)?,
        custom_title: row.get(8)?,
        color: row.get(9)?,
        url: row.get(10)?,
        title: row.get(11)?,
        favicon_key: row.get(12)?,
        history: row.get(13)?,
        cli_owner: row.get(14)?,
        session_storage: row.get(15)?,
    })
}

fn write_window(
    transaction: &Transaction,
    index: usize,
    window: &WindowSession,
    previous: Option<&WindowSession>,
) -> Result<()> {
    transaction.execute(
        "INSERT OR REPLACE INTO windows (position, active_panel, active_tab) VALUES (?1, ?2, ?3)",
        params![index, window.active_panel, window.active_tab],
    )?;
    if previous.is_none_or(|previous| previous.panels != window.panels) {
        write_panels(transaction, index, &window.panels)?;
    }
    let previous_tabs = previous.map_or(&[][..], |previous| &previous.tabs[..]);
    write_tabs(transaction, index, &window.tabs, previous_tabs)
}

fn write_panels(transaction: &Transaction, window: usize, panels: &[PanelSession]) -> Result<()> {
    transaction.execute("DELETE FROM panels WHERE window = ?1", [window])?;
    let mut insert = transaction.prepare(
        "INSERT INTO panels (window, position, id, active_tab, hidden) VALUES (?1, ?2, ?3, ?4, ?5)",
    )?;
    for (position, panel) in panels.iter().enumerate() {
        insert.execute(params![
            window,
            position,
            panel.id,
            panel.active_tab,
            panel.hidden
        ])?;
    }
    Ok(())
}

/// Replaces tab rows that moved or changed and deletes tabs that closed.
fn write_tabs(
    transaction: &Transaction,
    window: usize,
    tabs: &[TabSession],
    previous: &[TabSession],
) -> Result<()> {
    let mut stale: HashMap<TabId, (usize, &TabSession)> = previous
        .iter()
        .enumerate()
        .map(|(position, tab)| (tab.id, (position, tab)))
        .collect();
    let mut replace = transaction.prepare(&format!(
        "INSERT OR REPLACE INTO tabs (window, position, {TAB_COLUMNS}) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18)"
    ))?;
    for (position, tab) in tabs.iter().enumerate() {
        if stale.remove(&tab.id) == Some((position, tab)) {
            continue;
        }
        replace.execute(params![
            window,
            position,
            tab.id,
            tab.panel,
            tab.parent,
            tab.pinned,
            tab.folded,
            tab.keep_loaded,
            tab.linked_pin,
            tab.container,
            tab.custom_title,
            tab.color,
            tab.url,
            tab.title,
            tab.favicon_key,
            tab.history,
            tab.cli_owner,
            tab.session_storage,
        ])?;
    }
    let mut delete = transaction.prepare("DELETE FROM tabs WHERE window = ?1 AND id = ?2")?;
    for id in stale.into_keys() {
        delete.execute(params![window, id])?;
    }
    Ok(())
}

fn remove_windows_from(transaction: &Transaction, count: usize) -> Result<()> {
    for table in ["windows", "panels", "tabs"] {
        let column = if table == "windows" {
            "position"
        } else {
            "window"
        };
        transaction.execute(
            &format!("DELETE FROM {table} WHERE {column} >= ?1"),
            [count],
        )?;
    }
    Ok(())
}

/// Stored tab rows in display order, read through a separate connection.
#[cfg(test)]
fn tab_rows(path: &Path) -> Result<Vec<(usize, TabId, String)>> {
    let connection = Connection::open(path)?;
    let mut statement =
        connection.prepare("SELECT window, id, url FROM tabs ORDER BY window, position")?;
    let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

#[cfg(test)]
#[path = "database_tests.rs"]
mod tests;
