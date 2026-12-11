"""Read the browser's SQLite tab session in the shape of the former session.json.

Seat fixtures still write `data/browser/session.json`; the browser imports it once into
`session.sqlite` beside it and renames it to `session.json.imported`.
"""

import sqlite3
from contextlib import closing
from pathlib import Path

TAB_FIELDS = ("id", "panel", "parent", "pinned", "folded", "keep_loaded", "linked_pin",
              "container", "custom_title", "color", "url", "title", "favicon_key", "history")
FLAGS = {"pinned", "folded", "keep_loaded"}


def database_path(session):
    """The database beside a session.json path or inside a data/browser directory."""
    session = Path(session)
    return session / "session.sqlite" if session.is_dir() else session.with_name("session.sqlite")


def read_session(session):
    """Returns {"windows": [...]} as the browser last committed it.

    Raises FileNotFoundError before the browser has created the database.
    """
    path = database_path(session)
    if not path.exists():
        raise FileNotFoundError(path)
    with closing(sqlite3.connect(f"file:{path}?mode=ro", uri=True)) as connection:
        windows = connection.execute(
            "SELECT position, active_panel, active_tab FROM windows ORDER BY position").fetchall()
        return {"windows": [read_window(connection, *window) for window in windows]}


def read_window(connection, position, active_panel, active_tab):
    panels = connection.execute(
        "SELECT id, active_tab, hidden FROM panels WHERE window = ? ORDER BY position", (position,))
    tabs = connection.execute(
        f"SELECT {', '.join(TAB_FIELDS)} FROM tabs WHERE window = ? ORDER BY position", (position,))
    return {
        "active_panel": active_panel,
        "active_tab": active_tab,
        "panels": [{"id": id, "active_tab": tab, "hidden": bool(hidden)}
                   for id, tab, hidden in panels],
        "tabs": [{field: bool(value) if field in FLAGS else value
                  for field, value in zip(TAB_FIELDS, row)} for row in tabs],
    }


def session_files(session):
    """The bytes of the database and its WAL, to prove that nothing rewrote them."""
    path = database_path(session)
    return {suffix: (Path(f"{path}{suffix}").read_bytes() if Path(f"{path}{suffix}").exists() else None)
            for suffix in ("", "-wal")}


def last_write_ns(session):
    """The newest modification time of the database or its WAL."""
    path = database_path(session)
    return max(Path(f"{path}{suffix}").stat().st_mtime_ns
               for suffix in ("", "-wal") if Path(f"{path}{suffix}").exists())
