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
        for name in [
            "HOME",
            "XDG_CONFIG_HOME",
            "XDG_DATA_HOME",
            "XDG_STATE_HOME",
            "XDG_CACHE_HOME",
        ] {
            let path = directory.path().join(name);
            std::fs::create_dir_all(&path).with_context(|| format!("create isolated {name}"))?;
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
    use super::take_flag;

    #[test]
    fn automation_flag_is_opt_in() {
        assert!(take_flag(["browser".into(), "--automation".into(), "--help".into()]).unwrap());
        assert!(!take_flag(["browser".into()]).unwrap());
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
    fn inherited_environment_does_not_enable_automation() {
        assert!(!super::Profile::is_enabled());
    }
}
