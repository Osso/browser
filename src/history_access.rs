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
    Some(root.join(crate::APP_ID).join("history.jsonl"))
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
    fn empty_data_home_selects_the_home_profile() {
        assert_eq!(
            profile_history_path(Some("".into()), Some("/h".into())),
            Some(PathBuf::from(format!(
                "/h/.local/share/{}/history.jsonl",
                crate::APP_ID
            )))
        );
    }

    #[test]
    fn missing_history_resolves_through_symlinked_directories() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, dir.path().join("link")).unwrap();
        let path = dir.path().join("link/browser/history.jsonl");
        assert_eq!(
            canonical_history_path(&path).unwrap(),
            real.canonicalize().unwrap().join("browser/history.jsonl")
        );
        assert!(real.join("browser").is_dir());
    }

    #[test]
    fn an_unsearchable_history_directory_is_an_error_not_a_missing_file() {
        use std::os::unix::fs::PermissionsExt as _;
        if unsafe { libc::geteuid() } == 0 {
            return; // Root can ignore filesystem permissions.
        }
        let dir = tempfile::tempdir().unwrap();
        let locked = dir.path().join("locked");
        fs::create_dir(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        let result = canonical_history_path(&locked.join("history.jsonl"));
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(result.unwrap_err().kind(), ErrorKind::PermissionDenied);
    }

    #[test]
    fn a_bare_missing_file_name_resolves_in_the_working_directory() {
        let name = "missing-history-access-test.jsonl";
        assert_eq!(
            canonical_history_path(Path::new(name)).unwrap(),
            std::env::current_dir()
                .unwrap()
                .canonicalize()
                .unwrap()
                .join(name)
        );
    }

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
