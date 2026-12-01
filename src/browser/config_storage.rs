//! Inspection and selective cleanup for files in the local browser profile.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub(super) struct StorageEntry {
    pub label: &'static str,
    pub path: PathBuf,
    pub size: String,
}

pub(super) fn inspect_profile(preferences: &Path) -> Result<Vec<StorageEntry>, String> {
    let session = crate::session::default_path().map_err(|error| error.to_string())?;
    let bookmarks =
        crate::bookmarks::Bookmarks::default_path().map_err(|error| error.to_string())?;
    let history = crate::history::History::default_path()?;
    let files = [
        ("Preferences", preferences.to_owned()),
        ("Containers", preferences.with_file_name("containers.toml")),
        ("Session", session.clone()),
        ("History", history),
        ("Bookmarks", bookmarks),
    ];
    let mut entries: Vec<_> = files.into_iter().map(file_entry).collect();
    entries.push(icon_entry(favicon_cache(&session)));
    Ok(entries)
}

fn file_entry((label, path): (&'static str, PathBuf)) -> StorageEntry {
    let size = describe_size(fs::metadata(&path).map(|file| file.len()));
    StorageEntry { label, path, size }
}

fn describe_size(size: io::Result<u64>) -> String {
    match size {
        Ok(bytes) => format!("{bytes} bytes"),
        Err(error) if error.kind() == io::ErrorKind::NotFound => "Not created".into(),
        Err(error) => error.to_string(),
    }
}

fn icon_entry(path: PathBuf) -> StorageEntry {
    let size = describe_size(cache_size(&path));
    StorageEntry {
        label: "Session favicon cache",
        path,
        size,
    }
}

fn cache_size(path: &Path) -> io::Result<u64> {
    fs::read_dir(path)?.try_fold(0, |bytes, entry| {
        let entry = entry?;
        if entry.file_type()?.is_file() {
            return Ok(bytes + entry.metadata()?.len());
        }
        Ok(bytes)
    })
}

fn favicon_cache(session: &Path) -> PathBuf {
    session.with_file_name("session-icons")
}

pub(super) fn clear_session_favicons() -> Result<(), String> {
    let session = crate::session::default_path().map_err(|error| error.to_string())?;
    remove_favicon_cache(&session)
}

fn remove_favicon_cache(session: &Path) -> Result<(), String> {
    let cache = favicon_cache(session);
    match fs::remove_dir_all(&cache) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("Clear {}: {error}", cache.display())),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn clearing_favicons_removes_cached_pngs_without_touching_the_session() {
        let directory = tempfile::tempdir().unwrap();
        let session = directory.path().join("session.json");
        std::fs::write(&session, "saved windows").unwrap();
        let key = crate::session::cache_favicon(&session, b"cached image").unwrap();
        let icon = crate::session::favicon_path(&session, &key).unwrap();
        assert_eq!(
            super::cache_size(&super::favicon_cache(&session)).unwrap(),
            12
        );
        super::remove_favicon_cache(&session).unwrap();
        assert!(!icon.exists());
        assert_eq!(std::fs::read_to_string(session).unwrap(), "saved windows");
    }
}
