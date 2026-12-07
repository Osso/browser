use super::*;
use std::fs;
use std::process::Command;

const SCHEMA: &str = "
    CREATE TABLE moz_places (id INTEGER PRIMARY KEY, url TEXT NOT NULL, title TEXT);
    CREATE TABLE moz_historyvisits (id INTEGER PRIMARY KEY, place_id INTEGER NOT NULL,
        visit_date INTEGER NOT NULL, visit_type INTEGER NOT NULL);";
const VISITS: &str = "
    INSERT INTO moz_places VALUES
        (1, 'https://example.org/atlas', 'Firefox Atlas'),
        (2, 'http://example.org/birch', NULL),
        (3, 'place:folder=42', 'Internal'),
        (4, 'about:config', 'Config'),
        (5, 'moz-extension://abc', 'Extension'),
        (6, 'file:///tmp/tea', 'File'),
        (7, 'data:text/plain,tea', 'Data');
    INSERT INTO moz_historyvisits VALUES
        (1, 1, 4000001, 1), (2, 1, 4000002, 2), (3, 1, 4000002, 2),
        (4, 2, 2000000, 9), (5, 1, 3000000, 4), (6, 1, 3000000, 7),
        (7, 1, 3000000, 8), (8, 3, 3000000, 1), (9, 4, 3000000, 1),
        (10, 5, 3000000, 1), (11, 6, 3000000, 1), (12, 7, 3000000, 1),
        (13, 1, 5000000, 1);";

fn sqlite(db: &Path, commands: &[&str]) -> String {
    let output = Command::new("sqlite3")
        .args(["-batch", "-init", "/dev/null"])
        .arg(db)
        .args(commands)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn write_existing(path: &Path) {
    fs::write(path, concat!(
        "{\"t\":5000,\"url\":\"https://example.org/atlas\",\"title\":\"Original Atlas\"}\n",
        "{\"t\":5000,\"url\":\"https://example.org/atlas\",\"title\":\"Browser Atlas\",\"kind\":\"title\"}\n",
        "{\"t\":1000,\"url\":\"https://example.org/atlas\",\"title\":\"Earlier Atlas\"}\n",
    )).unwrap();
}

#[test]
fn imports_every_eligible_visit_and_merges_idempotently() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("places.sqlite");
    let output = dir.path().join("history.jsonl");
    sqlite(
        &db,
        &[
            "PRAGMA journal_mode=WAL;",
            SCHEMA,
            "PRAGMA wal_checkpoint(TRUNCATE);",
        ],
    );
    sqlite(&db, &[".dbconfig no_ckpt_on_close on", VISITS]);
    let original = fs::read(&db).unwrap();
    let wal = fs::read(places::wal_path(&db)).unwrap();
    write_existing(&output);

    let first = import_history(&db, &output).unwrap();
    assert_eq!(
        first,
        Counts {
            read: 13,
            non_http: 5,
            embed: 1,
            download: 1,
            framed_link: 1,
            duplicate: 2,
            imported: 3,
            date_range: Some((2_000_000, 4_000_002)),
        }
    );
    let records = read_existing(&output).unwrap().unwrap();
    let visits: Vec<_> = records
        .iter()
        .map(|record| {
            (
                record.timestamp_ms,
                record.t_us,
                record.url.as_str(),
                record.title.as_str(),
            )
        })
        .collect();
    assert_eq!(
        visits,
        [
            (1000, None, "https://example.org/atlas", "Earlier Atlas"),
            (2000, Some(2_000_000), "http://example.org/birch", ""),
            (
                4000,
                Some(4_000_001),
                "https://example.org/atlas",
                "Firefox Atlas"
            ),
            (
                4000,
                Some(4_000_002),
                "https://example.org/atlas",
                "Firefox Atlas"
            ),
            (5000, None, "https://example.org/atlas", "Browser Atlas"),
        ]
    );
    let merged = fs::read(&output).unwrap();
    let second = import_history(&db, &output).unwrap();
    assert_eq!(
        (second.imported, second.duplicate, second.date_range),
        (0, 5, None)
    );
    assert_eq!(fs::read(&output).unwrap(), merged);
    assert_eq!(fs::read(&db).unwrap(), original);
    assert_eq!(fs::read(places::wal_path(&db)).unwrap(), wal);
}

#[test]
fn fresh_import_orders_by_microsecond_then_places_visit_id() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("places.sqlite");
    let output = dir.path().join("history.jsonl");
    sqlite(
        &db,
        &[
            SCHEMA,
            "
        INSERT INTO moz_places VALUES (1, 'https://a.test/', 'A'), (2, 'https://b.test/', 'B');
        INSERT INTO moz_historyvisits VALUES
            (1, 1, 1234999, 1), (2, 2, 1234001, 1), (3, 1, 1234001, 1), (4, 2, 1234001, 1);",
        ],
    );
    let counts = import_history(&db, &output).unwrap();
    assert_eq!((counts.imported, counts.duplicate), (3, 1));
    let records = read_existing(&output).unwrap().unwrap();
    let ordered: Vec<_> = records
        .iter()
        .map(|record| (record.t_us, record.title.as_str()))
        .collect();
    assert_eq!(
        ordered,
        [
            (Some(1234001), "B"),
            (Some(1234001), "A"),
            (Some(1234999), "A")
        ]
    );
}

#[test]
fn merging_exact_timestamp_ties_keeps_existing_visits_first() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("places.sqlite");
    let output = dir.path().join("history.jsonl");
    sqlite(
        &db,
        &[
            SCHEMA,
            "INSERT INTO moz_places VALUES
                (1, 'https://a.test/', 'Imported A'), (2, 'https://b.test/', 'Imported B');
             INSERT INTO moz_historyvisits VALUES (2, 1, 5000000, 1), (1, 2, 5000000, 1);",
        ],
    );
    fs::write(
        &output,
        concat!(
            "{\"t\":5000,\"url\":\"https://c.test/\",\"title\":\"Existing C\"}\n",
            "{\"t\":5000,\"url\":\"https://d.test/\",\"title\":\"Existing D\"}\n",
        ),
    )
    .unwrap();

    assert_eq!(import_history(&db, &output).unwrap().imported, 2);
    let records = read_existing(&output).unwrap().unwrap();
    let titles: Vec<_> = records.iter().map(|record| record.title.as_str()).collect();
    assert_eq!(
        titles,
        ["Existing C", "Existing D", "Imported B", "Imported A"]
    );
}

#[test]
fn refuses_places_sidecar_destinations_before_creating_files() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("places.sqlite");
    sqlite(&db, &[SCHEMA, VISITS]);
    let original = fs::read(&db).unwrap();
    for filename in [
        "places.sqlite",
        "places.sqlite-wal",
        "places.sqlite-shm",
        "places.sqlite-journal",
    ] {
        let output = dir.path().join(filename);
        let error = import_history(&db, &output).unwrap_err();
        assert!(
            error
                .to_string()
                .contains("must not replace Firefox Places"),
            "{error:#}"
        );
    }
    assert_eq!(fs::read(&db).unwrap(), original);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn refuses_to_replace_open_history_even_through_a_symlink() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("places.sqlite");
    let output = dir.path().join("history.jsonl");
    let alias = dir.path().join("linked-history.jsonl");
    sqlite(&db, &[SCHEMA, VISITS]);
    write_existing(&output);
    std::os::unix::fs::symlink(&output, &alias).unwrap();
    let before = fs::read(&output).unwrap();

    for (browser_path, import_path) in [(&output, &output), (&alias, &output), (&output, &alias)] {
        let browser = History::open(browser_path.clone()).unwrap();
        let error = import_history(&db, import_path).unwrap_err();
        assert!(error.to_string().contains("close the browser"), "{error:#}");
        assert_eq!(fs::read(&output).unwrap(), before);
        drop(browser);
    }

    assert_eq!(import_history(&db, &alias).unwrap().imported, 3);
    assert_eq!(fs::read_link(&alias).unwrap(), output);
    let updated = read_existing(&output).unwrap().unwrap();
    assert_eq!(updated.len(), 5);
}

#[test]
fn leaves_existing_history_unchanged_if_it_cannot_replay_it() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("places.sqlite");
    let output = dir.path().join("history.jsonl");
    sqlite(&db, &[SCHEMA, VISITS]);
    let contents = b"{\"t\":1,\"url\":\"https://example.org\",\"title\":\"Existing\"}\n{partial\n";
    fs::write(&output, contents).unwrap();
    let error = import_history(&db, &output).unwrap_err();
    assert!(
        error.to_string().contains("line 2: malformed JSON"),
        "{error:#}"
    );
    assert_eq!(fs::read(&output).unwrap(), contents);
}

fn visit(url: &str, visit_date: i64) -> PlacesVisit {
    PlacesVisit {
        url: url.into(),
        title: None,
        visit_date,
        visit_type: 1,
    }
}

#[test]
fn arguments_allow_one_source_and_one_output() {
    let parse = |args: &[&str]| parse_args(args.iter().map(OsString::from));
    let args = parse(&["places.sqlite", "--force-out", "out.jsonl"]).unwrap();
    assert_eq!(
        (args.source, args.output),
        ("places.sqlite".into(), "out.jsonl".into())
    );
    for args in [
        &["a", "--force-out", "x", "--force-out", "y"][..],
        &["--verbose", "--force-out", "x"],
        &["a", "b", "--force-out", "x"],
        &["a", "--force-out"],
    ] {
        assert_eq!(parse(args).err().unwrap().to_string(), USAGE, "{args:?}");
    }
}

#[test]
fn uppercase_schemes_and_pre_epoch_visits_import_with_floored_milliseconds() {
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("history.jsonl");
    let rows = vec![visit("HTTPS://example.org/old", -1_500)];
    assert_eq!(merge_visits(&output, None, rows).unwrap().imported, 1);
    let records = read_existing(&output).unwrap().unwrap();
    assert_eq!(
        (records[0].timestamp_ms, records[0].t_us),
        (-2, Some(-1_500))
    );
}

#[test]
fn an_import_without_visits_creates_history_once_and_then_leaves_it_alone() {
    use std::os::unix::fs::MetadataExt as _;
    let dir = tempfile::tempdir().unwrap();
    let output = dir.path().join("history.jsonl");
    merge_visits(&output, None, Vec::new()).unwrap();
    assert_eq!(fs::read(&output).unwrap(), b"");
    write_existing(&output);
    let inode = fs::metadata(&output).unwrap().ino();
    let existing = read_existing(&output).unwrap().unwrap();
    merge_visits(&output, Some(&existing), Vec::new()).unwrap();
    assert_eq!(fs::metadata(&output).unwrap().ino(), inode);
}
