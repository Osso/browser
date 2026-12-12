//! Inspection and selective cleanup for files in the local browser profile.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct StorageEntry {
    pub label: &'static str,
    pub path: PathBuf,
    pub size: String,
}

pub(super) fn inspect_profile(preferences: &Path) -> Result<Vec<StorageEntry>, String> {
    let session = crate::session::default_path().map_err(|error| error.to_string())?;
    #[cfg(feature = "bookmarks")]
    let bookmarks =
        crate::bookmarks::Bookmarks::default_path().map_err(|error| error.to_string())?;
    #[cfg(feature = "history")]
    let history = crate::history::History::default_path()?;
    let files = [
        ("Preferences", preferences.to_owned()),
        #[cfg(feature = "containers")]
        ("Containers", preferences.with_file_name("containers.toml")),
        ("Session", session.clone()),
        #[cfg(feature = "history")]
        ("History", history),
        #[cfg(feature = "bookmarks")]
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

pub(in crate::browser) fn clear_session_favicons(cancel: &AtomicBool) -> Result<bool, String> {
    let session = crate::session::default_path().map_err(|error| error.to_string())?;
    remove_favicon_cache(&session, cancel)
}

fn remove_favicon_cache(session: &Path, cancel: &AtomicBool) -> Result<bool, String> {
    let cache = favicon_cache(session);
    clear_favicon_entries(&cache, session, cancel)
        .map_err(|error| format!("Clear {}: {error}", cache.display()))
}

fn clear_favicon_entries(cache: &Path, session: &Path, cancel: &AtomicBool) -> io::Result<bool> {
    let entries = match read_favicon_directory(cache) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Ok(!cancel.load(Ordering::Relaxed));
        }
        Err(error) => return Err(error),
    };
    for entry in entries {
        if cancel.load(Ordering::Relaxed) {
            return Ok(false);
        }
        remove_favicon_entry(&entry?, session)?;
    }
    Ok(!cancel.load(Ordering::Relaxed))
}

fn read_favicon_directory(cache: &Path) -> io::Result<fs::ReadDir> {
    if !fs::symlink_metadata(cache)?.is_dir() {
        return Err(io::Error::other("Favicon cache path is not a directory."));
    }
    fs::read_dir(cache)
}

fn remove_favicon_entry(entry: &fs::DirEntry, session: &Path) -> io::Result<()> {
    let file = entry.file_name();
    let key = file.to_str().and_then(|name| name.strip_suffix(".png"));
    let Some(path) = key.and_then(|key| crate::session::favicon_path(session, key)) else {
        return Ok(());
    };
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn storage_sizes_report_missing_files_separately_from_other_errors() {
        use super::describe_size;
        use std::io::{Error, ErrorKind};
        assert_eq!(describe_size(Ok(2048)), "2048 bytes");
        assert_eq!(
            describe_size(Err(Error::from(ErrorKind::NotFound))),
            "Not created"
        );
        assert_eq!(
            describe_size(Err(Error::other("disk unplugged"))),
            "disk unplugged"
        );
    }

    #[test]
    fn a_favicon_removed_after_listing_is_not_an_error() {
        let directory = tempfile::tempdir().unwrap();
        let session = directory.path().join("session.json");
        let key = crate::session::cache_favicon(&session, b"\x89PNG\r\n\x1a\nicon").unwrap();
        let cache = session.with_file_name("session-icons");
        let entry = fs::read_dir(&cache).unwrap().next().unwrap().unwrap();
        fs::remove_file(cache.join(format!("{key}.png"))).unwrap();
        remove_favicon_entry(&entry, &session).unwrap();
    }

    #[test]
    fn a_favicon_that_cannot_be_removed_is_reported() {
        let directory = tempfile::tempdir().unwrap();
        let session = directory.path().join("session.json");
        let key = crate::session::cache_favicon(&session, b"\x89PNG\r\n\x1a\nicon").unwrap();
        let cache = session.with_file_name("session-icons");
        let icon = cache.join(format!("{key}.png"));
        fs::remove_file(&icon).unwrap();
        fs::create_dir(&icon).unwrap();
        let entry = fs::read_dir(&cache).unwrap().next().unwrap().unwrap();
        assert!(remove_favicon_entry(&entry, &session).is_err());
        assert!(icon.is_dir());
    }

    #[test]
    fn clearing_an_absent_favicon_cache_respects_cancellation_without_creating_files() {
        let directory = tempfile::tempdir().unwrap();
        let session = directory.path().join("session.json");
        fs::write(&session, b"saved windows").unwrap();
        let cache = favicon_cache(&session);
        assert!(!cache.exists());

        assert!(remove_favicon_cache(&session, &AtomicBool::new(false)).unwrap());
        assert!(!remove_favicon_cache(&session, &AtomicBool::new(true)).unwrap());
        assert!(remove_favicon_cache(&session, &AtomicBool::new(false)).unwrap());
        assert!(!cache.exists());
        assert_eq!(fs::read(&session).unwrap(), b"saved windows");
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 1);
    }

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
        assert!(remove_favicon_cache(&session, &AtomicBool::new(false)).unwrap());
        assert!(!icon.exists());
        assert_eq!(std::fs::read_to_string(session).unwrap(), "saved windows");
    }

    #[test]
    fn clearing_favicons_preserves_unrelated_cache_entries() {
        let directory = tempfile::tempdir().unwrap();
        let session = directory.path().join("session.json");
        let key = crate::session::cache_favicon(&session, b"cached image").unwrap();
        let icon = crate::session::favicon_path(&session, &key).unwrap();
        let cache = favicon_cache(&session);
        let notes = cache.join("notes.txt");
        fs::write(&notes, b"keep notes").unwrap();
        let archive = cache.join("archive");
        fs::create_dir(&archive).unwrap();
        let archived_icon = archive.join(icon.file_name().unwrap());
        fs::write(&archived_icon, b"archived image").unwrap();

        assert!(remove_favicon_cache(&session, &AtomicBool::new(false)).unwrap());
        assert!(!icon.exists());
        assert_eq!(fs::read(notes).unwrap(), b"keep notes");
        assert_eq!(fs::read(archived_icon).unwrap(), b"archived image");
    }

    #[test]
    fn clearing_favicons_does_not_follow_a_cache_directory_symlink() {
        let directory = tempfile::tempdir().unwrap();
        let session = directory.path().join("session.json");
        let other = directory.path().join("not-the-cache");
        fs::create_dir(&other).unwrap();
        let png = other.join(format!("{}.png", "1".repeat(64)));
        fs::write(&png, b"do not delete").unwrap();
        std::os::unix::fs::symlink(other, favicon_cache(&session)).unwrap();
        let result = remove_favicon_cache(&session, &AtomicBool::new(false));
        assert!(result.is_err());
        assert_eq!(fs::read(png).unwrap(), b"do not delete");
    }

    #[test]
    fn cancellation_preserves_pending_favicon_files() {
        let directory = tempfile::tempdir().unwrap();
        let session = directory.path().join("session.json");
        let key = crate::session::cache_favicon(&session, b"pending image").unwrap();
        let icon = crate::session::favicon_path(&session, &key).unwrap();
        assert!(!remove_favicon_cache(&session, &AtomicBool::new(true)).unwrap());
        assert_eq!(std::fs::read(icon).unwrap(), b"pending image");
    }
}
