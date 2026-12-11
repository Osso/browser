//! Import a copy of Firefox Places. Requires the `sqlite3` CLI.

#[path = "../src/app_id.rs"]
mod app_id;
#[path = "../src/bookmarks.rs"]
pub mod bookmarks;

use app_id::APP_ID;

use std::collections::HashMap;
use std::path::Path;
use std::process::Command;

use anyhow::{Context as _, Result, ensure};
use bookmarks::{BookmarkId, Bookmarks, Kind, MENU, OTHER, TOOLBAR};
use serde::Deserialize;

const QUERY: &str = "SELECT b.id, b.parent, b.guid, b.type AS kind, b.title, p.url,
    COALESCE(b.dateAdded, 0) AS added
    FROM moz_bookmarks AS b LEFT JOIN moz_places AS p ON p.id = b.fk
    ORDER BY b.parent, b.position, b.id";
const FIREFOX_ROOTS: [(&str, BookmarkId); 3] = [
    ("toolbar_____", TOOLBAR),
    ("menu________", MENU),
    ("unfiled_____", OTHER),
];

#[derive(Deserialize)]
struct PlacesRow {
    id: i64,
    parent: i64,
    guid: String,
    kind: u8,
    title: Option<String>,
    url: Option<String>,
    added: i64,
}

/// Read the supplied copy without modifying it; do not discover a Firefox profile.
pub fn import_firefox_places(places_path: &Path) -> Result<Bookmarks> {
    let rows = read_places_rows(places_path)?;
    build_tree(&rows)
}

fn read_places_rows(path: &Path) -> Result<Vec<PlacesRow>> {
    let path = path
        .canonicalize()
        .with_context(|| format!("open Places copy {}", path.display()))?;
    let output = Command::new("sqlite3")
        .args(["-batch", "-readonly", "-json", "-init", "/dev/null"])
        .arg(&path)
        .arg(QUERY)
        .output()
        .context("run sqlite3 to read Places copy")?;
    ensure!(
        output.status.success(),
        "read Places copy {}: {}",
        path.display(),
        String::from_utf8_lossy(&output.stderr).trim()
    );
    if output.stdout.is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_slice(&output.stdout).context("decode Firefox bookmark rows")
}

fn build_tree(rows: &[PlacesRow]) -> Result<Bookmarks> {
    let mut tree = Bookmarks::default();
    let mut children: HashMap<i64, Vec<&PlacesRow>> = HashMap::new();
    for row in rows {
        children.entry(row.parent).or_default().push(row);
    }
    for (guid, destination) in FIREFOX_ROOTS {
        let root = rows
            .iter()
            .find(|row| row.guid == guid)
            .with_context(|| format!("missing Firefox root {guid}"))?;
        import_children(&mut tree, &children, root.id, destination)?;
    }
    import_mobile(&mut tree, &children, rows)?;
    Ok(tree)
}

fn import_mobile(
    tree: &mut Bookmarks,
    children: &HashMap<i64, Vec<&PlacesRow>>,
    rows: &[PlacesRow],
) -> Result<()> {
    let mobile = rows.iter().find(|row| row.guid == "mobile______");
    let Some(root) = mobile.filter(|row| children.contains_key(&row.id)) else {
        return Ok(());
    };
    let destination = tree.insert(
        OTHER,
        Kind::Folder,
        "Mobile Bookmarks".into(),
        None,
        root.added,
    )?;
    import_children(tree, children, root.id, destination)
}

fn import_children(
    tree: &mut Bookmarks,
    children: &HashMap<i64, Vec<&PlacesRow>>,
    source: i64,
    destination: BookmarkId,
) -> Result<()> {
    let Some(rows) = children.get(&source) else {
        return Ok(());
    };
    for row in rows {
        let (kind, title, url) = translate_row(row)?;
        let id = tree
            .insert(destination, kind, title, url, row.added)
            .with_context(|| format!("import Firefox bookmark {}", row.id))?;
        if kind == Kind::Folder {
            import_children(tree, children, row.id, id)?;
        }
    }
    Ok(())
}

fn translate_row(row: &PlacesRow) -> Result<(Kind, String, Option<String>)> {
    let title = row.title.as_deref().unwrap_or_default();
    match row.kind {
        1 => Ok((Kind::Bookmark, title.into(), row.url.clone())),
        2 => {
            let title = if title.trim().is_empty() {
                "Untitled folder"
            } else {
                title
            };
            Ok((Kind::Folder, title.into(), None))
        }
        3 => Ok((Kind::Separator, String::new(), None)),
        kind => anyhow::bail!("unknown Places bookmark type {kind} on row {}", row.id),
    }
}

fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let copy = args
        .next()
        .context("usage: import_bookmarks COPY_OF_PLACES.SQLITE")?;
    ensure!(
        args.next().is_none(),
        "usage: import_bookmarks COPY_OF_PLACES.SQLITE"
    );
    let tree = import_firefox_places(Path::new(&copy))?;
    let output_path = Bookmarks::default_path()?;
    tree.save_new(&output_path)?;
    println!("Wrote {}", output_path.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLACES_SCHEMA: &str = "
        CREATE TABLE moz_places (id INTEGER PRIMARY KEY, url TEXT);
        CREATE TABLE moz_bookmarks (id INTEGER PRIMARY KEY, parent INTEGER, guid TEXT,
            type INTEGER, title TEXT, fk INTEGER, position INTEGER, dateAdded INTEGER);";

    fn create_places(path: &Path, rows: &str) {
        let output = Command::new("sqlite3")
            .args(["-batch", "-init", "/dev/null"])
            .arg(path)
            .args([PLACES_SCHEMA, rows])
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    #[test]
    fn imports_a_synthetic_places_copy_in_order_without_modifying_it() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("places.sqlite");
        let rows = "
            INSERT INTO moz_places VALUES
                (1, 'https://example.org/atlas'), (2, 'https://example.org/birch'),
                (3, 'https://example.org/cedar'), (4, 'https://example.org/dune'),
                (5, 'https://example.org/fjord');
            INSERT INTO moz_bookmarks VALUES
                (1, 0, 'root________', 2, '', NULL, 0, 0),
                (2, 1, 'menu________', 2, '', NULL, 0, 0),
                (3, 1, 'toolbar_____', 2, '', NULL, 1, 0),
                (4, 1, 'unfiled_____', 2, '', NULL, 2, 0),
                (5, 1, 'mobile______', 2, '', NULL, 3, 0),
                (9, 3, 'atlas_______', 1, 'Atlas', 1, 2, 100),
                (10, 3, 'research____', 2, 'Research', NULL, 0, 101),
                (11, 3, 'sep_________', 3, NULL, NULL, 1, 102),
                (12, 10, 'birch_______', 1, 'Birch', 2, 0, 103),
                (13, 2, 'cedar_______', 1, 'Cedar', 3, 0, 104),
                (14, 4, 'dune________', 1, 'Dune', 4, 0, 105),
                (15, 5, 'fjord_______', 1, 'Fjord', 5, 0, 106);";
        create_places(&database, rows);
        let original = std::fs::read(&database).unwrap();
        let result = import_firefox_places(&database).unwrap();
        let output = dir.path().join("bookmarks.json");
        result.save_new(&output).unwrap();
        assert_eq!(std::fs::read(&database).unwrap(), original);
        let tree = Bookmarks::load(&output).unwrap();
        let toolbar = tree.children(TOOLBAR);
        assert_eq!(toolbar.len(), 3);
        assert_eq!(
            (toolbar[0].title.as_str(), toolbar[0].added),
            ("Research", 101)
        );
        assert_eq!(toolbar[1].kind, Kind::Separator);
        assert_eq!(toolbar[2].title, "Atlas");
        assert_eq!(
            tree.children(toolbar[0].id)[0].url.as_deref(),
            Some("https://example.org/birch")
        );
        assert_eq!(tree.children(MENU)[0].title, "Cedar");
        assert_eq!(tree.children(OTHER)[0].title, "Dune");
        let mobile = tree.children(OTHER)[1];
        assert_eq!(mobile.title, "Mobile Bookmarks");
        assert_eq!(tree.children(mobile.id)[0].title, "Fjord");
    }

    #[test]
    fn rejects_a_bookmark_without_a_joined_url_and_keeps_the_database_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let database = dir.path().join("places.sqlite");
        create_places(
            &database,
            "INSERT INTO moz_bookmarks VALUES
                (1, 0, 'root________', 2, '', NULL, 0, 0),
                (2, 1, 'menu________', 2, '', NULL, 0, 0),
                (3, 1, 'toolbar_____', 2, '', NULL, 1, 0),
                (4, 1, 'unfiled_____', 2, '', NULL, 2, 0),
                (42, 3, 'missing_____', 1, 'Missing URL', 99, 0, 100);",
        );
        let original = std::fs::read(&database).unwrap();

        let error = import_firefox_places(&database)
            .err()
            .expect("reject a missing URL");

        assert_eq!(error.to_string(), "import Firefox bookmark 42");
        assert_eq!(
            error.root_cause().to_string(),
            "URL does not match bookmark type"
        );
        assert_eq!(std::fs::read(&database).unwrap(), original);
    }

    fn row(id: i64, parent: i64, guid: &str, kind: u8, title: Option<&str>) -> PlacesRow {
        PlacesRow {
            id,
            parent,
            guid: guid.into(),
            kind,
            title: title.map(Into::into),
            url: None,
            added: 0,
        }
    }

    #[test]
    fn blank_folders_get_a_title_and_an_empty_mobile_root_is_skipped() {
        let rows = [
            row(2, 1, "menu________", 2, None),
            row(3, 1, "toolbar_____", 2, None),
            row(4, 1, "unfiled_____", 2, None),
            row(5, 1, "mobile______", 2, None),
            row(10, 3, "blank_______", 2, Some("  ")),
            row(11, 3, "untitled____", 2, None),
        ];
        let tree = build_tree(&rows).unwrap();
        let titles: Vec<_> = tree
            .children(TOOLBAR)
            .iter()
            .map(|folder| folder.title.as_str())
            .collect();
        assert_eq!(titles, ["Untitled folder", "Untitled folder"]);
        assert!(tree.children(OTHER).is_empty());
    }
}
