//! Coordinate imports and browser access with a stable lock beside the JSONL file.

use std::ffi::OsString;
use std::fs::{self, File, TryLockError};
use std::io::{self, ErrorKind};
use std::path::{Path, PathBuf};

pub fn profile_history_path(data: Option<OsString>, home: Option<OsString>) -> Option<PathBuf> {
    let root = data
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| home.map(|home| PathBuf::from(home).join(".local/share")))?;
    Some(root.join("browser/history.jsonl"))
}

pub fn canonical_history_path(path: &Path) -> io::Result<PathBuf> {
    match path.symlink_metadata() {
        Ok(_) => return path.canonicalize(),
        Err(error) if error.kind() == ErrorKind::NotFound => (),
        Err(error) => return Err(error),
    }
    let name = path.file_name().ok_or(ErrorKind::InvalidInput)?;
    let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
    let parent = parent.unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(parent)?;
    Ok(parent.canonicalize()?.join(name))
}

pub enum HistoryAccess {
    Browser,
    Import,
}

pub fn lock_history(path: &Path, access: HistoryAccess) -> Result<File, String> {
    let name = path.file_name().ok_or("missing history file name")?;
    let mut lock_name = name.to_os_string();
    lock_name.push(".lock");
    let lock_path = path.with_file_name(lock_name);
    let file = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&lock_path)
        .map_err(|error| format!("open history lock {}: {error}", lock_path.display()))?;
    let result = match access {
        HistoryAccess::Browser => file.try_lock_shared(),
        HistoryAccess::Import => file.try_lock(),
    };
    match result {
        Ok(()) => Ok(file),
        Err(TryLockError::WouldBlock) => Err(format!(
            "history file {} is in use; close the browser or wait for the import to finish",
            path.display()
        )),
        Err(TryLockError::Error(error)) => {
            Err(format!("lock history file {}: {error}", path.display()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_import_lock_survives_atomic_file_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let history = dir.path().join("history.jsonl");
        let replacement = dir.path().join("replacement.jsonl");
        fs::write(&history, "old history\n").unwrap();
        let import = lock_history(&history, HistoryAccess::Import).unwrap();

        fs::write(&replacement, "new history\n").unwrap();
        fs::rename(&replacement, &history).unwrap();

        let error = lock_history(&history, HistoryAccess::Browser).unwrap_err();
        assert!(error.contains("is in use"), "{error}");
        drop(import);
        let _browser = lock_history(&history, HistoryAccess::Browser).unwrap();
        assert_eq!(fs::read_to_string(&history).unwrap(), "new history\n");
    }
}
