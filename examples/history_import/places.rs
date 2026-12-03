use std::fs::{self, Metadata};
use std::io::{self, ErrorKind};
use std::os::unix::fs::MetadataExt as _;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{Context as _, Result, ensure};
use serde::Deserialize;

const QUERY: &str = "SELECT p.url, p.title, v.visit_date, v.visit_type
    FROM moz_historyvisits AS v JOIN moz_places AS p ON p.id = v.place_id
    ORDER BY v.visit_date, v.id";
const SNAPSHOT_RETRIES: u32 = 5;

#[derive(Deserialize)]
pub struct PlacesVisit {
    pub url: String,
    pub title: Option<String>,
    pub visit_date: i64,
    pub visit_type: i64,
}

pub fn read_visits(source: &Path) -> Result<Vec<PlacesVisit>> {
    for attempt in 0..=SNAPSHOT_RETRIES {
        let workspace = tempfile::tempdir().context("create private Places snapshot directory")?;
        let copy = workspace.path().join("places.sqlite");
        let stable = copy_snapshot(source, &copy)
            .with_context(|| format!("copy Firefox Places database {}", source.display()))?;
        if stable {
            return query_visits(&copy);
        }
        if attempt < SNAPSHOT_RETRIES {
            std::thread::sleep(Duration::from_millis(10 << attempt));
        }
    }
    anyhow::bail!(
        "Firefox changed {} during each copy; try again when it is idle",
        source.display()
    )
}

pub fn is_database_path(source: &Path, output: &Path) -> bool {
    output == source
        || ["-wal", "-shm", "-journal"]
            .iter()
            .any(|suffix| output == sidecar_path(source, suffix))
}

pub fn wal_path(path: &Path) -> PathBuf {
    sidecar_path(path, "-wal")
}

fn sidecar_path(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

fn copy_snapshot(source: &Path, copy: &Path) -> io::Result<bool> {
    let wal = wal_path(source);
    let before = snapshot_version(source, &wal)?;
    fs::copy(source, copy)?;
    if before.wal.is_some() {
        match fs::copy(&wal, wal_path(copy)) {
            Ok(_) => (),
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error),
        }
    }
    Ok(before == snapshot_version(source, &wal)?)
}

#[derive(PartialEq, Eq)]
struct SnapshotVersion {
    database: FileVersion,
    wal: Option<FileVersion>,
}

fn snapshot_version(source: &Path, wal: &Path) -> io::Result<SnapshotVersion> {
    let database = FileVersion::from(fs::metadata(source)?);
    let wal = match fs::metadata(wal) {
        Ok(metadata) => Some(FileVersion::from(metadata)),
        Err(error) if error.kind() == ErrorKind::NotFound => None,
        Err(error) => return Err(error),
    };
    Ok(SnapshotVersion { database, wal })
}

#[derive(PartialEq, Eq)]
struct FileVersion {
    inode: u64,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}

impl From<Metadata> for FileVersion {
    fn from(metadata: Metadata) -> Self {
        Self {
            inode: metadata.ino(),
            size: metadata.len(),
            modified: (metadata.mtime(), metadata.mtime_nsec()),
            changed: (metadata.ctime(), metadata.ctime_nsec()),
        }
    }
}

fn query_visits(copy: &Path) -> Result<Vec<PlacesVisit>> {
    let output = Command::new("sqlite3")
        .args(["-batch", "-readonly", "-json", "-init", "/dev/null"])
        .arg(copy)
        .arg(QUERY)
        .output()
        .context("run sqlite3 to read Places copy")?;
    ensure!(
        output.status.success(),
        "read Places copy: {}",
        String::from_utf8_lossy(&output.stderr).trim()
    );
    if output.stdout.is_empty() {
        return Ok(Vec::new());
    }
    serde_json::from_slice(&output.stdout).context("decode Firefox visit rows")
}
