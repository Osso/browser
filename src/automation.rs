use std::env;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result};
use tempfile::TempDir;

static ENABLED: AtomicBool = AtomicBool::new(false);

#[derive(Clone)]
pub(crate) struct Profile {
    _directory: Arc<TempDir>,
}

impl Profile {
    pub(crate) fn create() -> Result<Self> {
        let directory = tempfile::Builder::new()
            .prefix("browser-automation-")
            .tempdir()
            .context("create isolated automation profile")?;
        for (name, path) in create_profile_roots(directory.path())? {
            // This runs before GPUI or WebKit creates worker threads.
            unsafe { env::set_var(name, path) };
        }
        ENABLED.store(true, Ordering::Release);
        Ok(Self {
            _directory: Arc::new(directory),
        })
    }

    pub(crate) fn is_enabled() -> bool {
        ENABLED.load(Ordering::Acquire)
    }
}

fn create_profile_roots(root: &std::path::Path) -> Result<Vec<(&'static str, std::path::PathBuf)>> {
    [
        "HOME",
        "XDG_CONFIG_HOME",
        "XDG_DATA_HOME",
        "XDG_STATE_HOME",
        "XDG_CACHE_HOME",
    ]
    .into_iter()
    .map(|name| {
        let path = root.join(name);
        std::fs::create_dir_all(&path).with_context(|| format!("create isolated {name}"))?;
        Ok((name, path))
    })
    .collect()
}

pub(crate) fn take_flag(args: impl IntoIterator<Item = String>) -> Result<bool> {
    let mut automation = false;
    for arg in args {
        if arg == "--automation" {
            anyhow::ensure!(!automation, "--automation was specified more than once");
            automation = true;
        }
    }
    Ok(automation)
}

#[cfg(test)]
mod tests {
    use super::{Profile, create_profile_roots, take_flag};

    #[test]
    fn automation_flag_is_opt_in() {
        assert!(take_flag(["browser".into(), "--automation".into(), "--help".into()]).unwrap());
        assert!(!take_flag(["browser".into()]).unwrap());
        // Only the exact flag opts in to the disposable automation profile.
        assert!(!take_flag(["browser".into(), "--automation=false".into()]).unwrap());
    }

    #[test]
    fn duplicate_automation_flag_is_rejected() {
        assert!(
            take_flag([
                "browser".into(),
                "--automation".into(),
                "--automation".into()
            ])
            .is_err()
        );
    }

    #[test]
    fn automation_is_disabled_by_default() {
        assert!(!Profile::is_enabled());
    }

    #[test]
    fn profile_roots_are_fresh_and_distinct() {
        let directory = tempfile::tempdir().unwrap();
        let roots = create_profile_roots(directory.path()).unwrap();
        assert_eq!(roots.len(), 5);
        for (_, path) in &roots {
            assert!(path.starts_with(directory.path()));
            assert!(path.is_dir());
        }
        assert_eq!(
            roots
                .iter()
                .map(|(_, path)| path)
                .collect::<std::collections::HashSet<_>>()
                .len(),
            5
        );
    }

    #[test]
    fn failed_profile_setup_does_not_enable_automation() {
        let directory = tempfile::tempdir().unwrap();
        let not_a_directory = directory.path().join("file");
        std::fs::write(&not_a_directory, "block").unwrap();
        assert!(create_profile_roots(&not_a_directory).is_err());
        assert!(!Profile::is_enabled());
    }
}
