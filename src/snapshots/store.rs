use std::fs::{self, File};
use std::io::{self, BufReader, ErrorKind, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use chrono::{DateTime, Utc};
use serde::Serialize;

use super::{Limit, Snapshot};

const PREFIX: &str = "snapshot-";
const TIMESTAMP_WIDTH: usize = 19;

pub(crate) struct Store(PathBuf);

#[derive(Serialize)]
struct CapturedSnapshot<'a> {
    capture_profile: &'a str,
    #[serde(flatten)]
    snapshot: &'a Snapshot,
}

pub(crate) struct Entry {
    pub(crate) path: PathBuf,
    pub(crate) created: DateTime<Utc>,
    pub(crate) size: u64,
}

impl Store {
    pub(crate) fn beside_session(session: &Path) -> Self {
        Self(session.with_file_name("snapshots"))
    }

    pub(crate) fn list(&self) -> Result<Vec<Entry>> {
        let files = match fs::read_dir(&self.0) {
            Ok(files) => files,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error).with_context(|| format!("List {}", self.0.display())),
        };
        let mut entries = Vec::new();
        for file in files {
            let file = file?;
            if let Some(entry) = Entry::from_file(file)? {
                entries.push(entry);
            }
        }
        entries.sort_unstable_by(|left, right| {
            (right.created, &right.path).cmp(&(left.created, &left.path))
        });
        Ok(entries)
    }

    pub(crate) fn write_capture(&self, snapshot: &Snapshot) -> Result<PathBuf> {
        let capture_profile = self.load_or_create_profile_id()?;
        let capture = CapturedSnapshot {
            capture_profile: &capture_profile,
            snapshot,
        };
        self.write_bytes(snapshot.created, &serde_json::to_vec_pretty(&capture)?)
    }

    pub(crate) fn write_import(&self, snapshot: &Snapshot) -> Result<PathBuf> {
        self.write_bytes(snapshot.created, &serde_json::to_vec_pretty(snapshot)?)
    }

    fn write_bytes(&self, created: DateTime<Utc>, bytes: &[u8]) -> Result<PathBuf> {
        let prefix = format!(
            "{PREFIX}{:0TIMESTAMP_WIDTH$}-",
            created
                .timestamp_nanos_opt()
                .context("Invalid snapshot date")?
        );
        write_unique(&self.0, &prefix, "json", bytes)
    }

    fn profile_id_path(&self) -> PathBuf {
        self.0.with_file_name("snapshot-profile")
    }

    fn read_profile_id(&self) -> Result<Option<String>> {
        let path = self.profile_id_path();
        match fs::read_to_string(&path) {
            Ok(id) => Ok(Some(id)),
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error).with_context(|| format!("Read {}", path.display())),
        }
    }

    fn load_or_create_profile_id(&self) -> Result<String> {
        if let Some(id) = self.read_profile_id()? {
            return Ok(id);
        }
        let path = self.profile_id_path();
        let id = glib::uuid_string_random().to_string();
        let result = write_new(&path, id.as_bytes());
        if let Err(error) = result {
            if error
                .downcast_ref::<io::Error>()
                .is_some_and(|error| error.kind() == ErrorKind::AlreadyExists)
            {
                return self
                    .read_profile_id()?
                    .context("Snapshot profile ID disappeared");
            }
            return Err(error);
        }
        Ok(id)
    }

    pub(crate) fn prune(&self, limit: Limit, now: DateTime<Utc>) -> Result<()> {
        if matches!(limit, Limit::Unlimited) {
            return Ok(());
        }
        for entry in expired(self.list()?, limit, now) {
            entry.remove()?;
        }
        Ok(())
    }

    pub(crate) fn read_import(path: &Path) -> Result<Snapshot> {
        let read = || -> Result<Snapshot> {
            let data: serde_json::Value =
                serde_json::from_reader(BufReader::new(File::open(path)?))?;
            let mut snapshot = if data.get("version").is_some() {
                serde_json::from_value::<Snapshot>(data)?
            } else {
                serde_json::from_value::<super::sidebery::Export>(data)?.convert()?
            };
            snapshot.validate()?;
            snapshot.capture_profile = None;
            snapshot.discard_profile_data();
            Ok(snapshot)
        };
        read().with_context(|| format!("Import snapshot {}", path.display()))
    }

    pub(crate) fn read(&self, path: &Path) -> Result<Snapshot> {
        let decode = || -> Result<Snapshot> {
            let mut snapshot: Snapshot =
                serde_json::from_reader(BufReader::new(File::open(path)?))?;
            snapshot.validate()?;
            if snapshot.is_local_capture() && snapshot.capture_profile != self.read_profile_id()? {
                snapshot.capture_profile = None;
            }
            snapshot.discard_profile_data();
            Ok(snapshot)
        };
        decode().with_context(|| format!("Read snapshot {}", path.display()))
    }
}

impl Entry {
    fn from_file(file: fs::DirEntry) -> Result<Option<Self>> {
        let path = file.path();
        let Some(created) = file_date(&path) else {
            return Ok(None);
        };
        if !file.file_type()?.is_file() {
            return Ok(None);
        }
        Ok(Some(Self {
            path,
            created,
            size: file.metadata()?.len(),
        }))
    }

    pub(crate) fn remove(&self) -> Result<()> {
        fs::remove_file(&self.path)
            .with_context(|| format!("Remove snapshot {}", self.path.display()))
    }
}

fn file_date(path: &Path) -> Option<DateTime<Utc>> {
    if path.extension()?.to_str()? != "json" {
        return None;
    }
    let name = path.file_stem()?.to_str()?.strip_prefix(PREFIX)?;
    // A leading minus sign belongs to the timestamp, not the suffix.
    let (separator, _) = name.match_indices('-').find(|&(index, _)| index != 0)?;
    let key = &name[..separator];
    let extended_negative = key.starts_with('-') && key.len() == TIMESTAMP_WIDTH + 1;
    if key.len() != TIMESTAMP_WIDTH && !extended_negative {
        return None;
    }
    Some(DateTime::from_timestamp_nanos(key.parse().ok()?))
}

fn expired(entries: Vec<Entry>, limit: Limit, now: DateTime<Utc>) -> impl Iterator<Item = Entry> {
    let mut bytes = 0_u64;
    entries
        .into_iter()
        .enumerate()
        .filter_map(move |(index, entry)| {
            bytes = bytes.saturating_add(entry.size);
            let exceeds = match limit {
                Limit::Unlimited => false,
                Limit::Count(count) => index as u64 >= count,
                Limit::Bytes(max) => bytes > max,
                Limit::Age(max) => (now - entry.created).to_std().is_ok_and(|age| age > max),
            };
            (index > 0 && exceeds).then_some(entry)
        })
}

pub(super) fn write_unique(dir: &Path, prefix: &str, ext: &str, bytes: &[u8]) -> Result<PathBuf> {
    let write = || -> Result<PathBuf> {
        fs::create_dir_all(dir)?;
        let temp = tempfile::Builder::new().prefix(".").tempfile_in(dir)?;
        let suffix = temp
            .path()
            .file_name()
            .and_then(|name| name.to_str())
            .context("Invalid temporary file name")?;
        let path = dir.join(format!("{prefix}{}.{ext}", suffix.trim_start_matches('.')));
        persist_new(temp, &path, bytes)?;
        Ok(path)
    };
    write().with_context(|| format!("Save snapshot in {}", dir.display()))
}

pub(super) fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    let write = || -> Result<()> {
        let dir = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .context("Use an absolute file path")?;
        fs::create_dir_all(dir)?;
        persist_new(tempfile::NamedTempFile::new_in(dir)?, path, bytes)
    };
    write().with_context(|| format!("Export snapshot to {}", path.display()))
}

pub(super) fn write_auto_export(path: &Path, bytes: &[u8]) -> Result<()> {
    crate::session::write_atomic(path, |file| Ok(file.write_all(bytes)?))
        .with_context(|| format!("Auto-export snapshot to {}", path.display()))
}

fn persist_new(mut temp: tempfile::NamedTempFile, path: &Path, bytes: &[u8]) -> Result<()> {
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist_noclobber(path).map_err(io::Error::from)?;
    Ok(())
}
