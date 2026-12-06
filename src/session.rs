//! On-disk browser session. Tab identifiers are local to each window.

use std::env;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context as _, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub type TabId = u64;

pub(crate) fn session_panel_key(id: crate::tabs::PanelId) -> String {
    const ORIGINAL_PANEL_KEYS: &[&str] = &["tabs", "reddit", "youtube", "globalcomix"];
    ORIGINAL_PANEL_KEYS
        .get(id)
        .map_or_else(|| format!("panel-{id}"), |key| (*key).to_owned())
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionFile {
    pub windows: Vec<WindowSession>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WindowSession {
    pub active_panel: String,
    pub active_tab: Option<TabId>,
    pub panels: Vec<PanelSession>,
    /// Pinned tabs first, followed by the panel trees in display order (preorder).
    pub tabs: Vec<TabSession>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PanelSession {
    pub id: String,
    pub active_tab: Option<TabId>,
    #[serde(default)]
    pub hidden: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TabSession {
    pub id: TabId,
    pub panel: String,
    pub parent: Option<TabId>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub folded: bool,
    #[serde(default)]
    pub keep_loaded: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linked_pin: Option<TabId>,
    pub container: Option<String>,
    pub custom_title: Option<String>,
    pub color: Option<u32>,
    pub url: String,
    pub title: String,
    pub favicon_key: Option<String>,
    /// Standard base64 of the serialized WebKit back/forward session state.
    pub history: Option<String>,
}

impl SessionFile {
    pub fn read(path: &Path) -> Result<Option<Self>> {
        let file = match File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error).with_context(|| format!("open {}", path.display())),
        };
        serde_json::from_reader(BufReader::new(file))
            .with_context(|| format!("decode {}", path.display()))
            .map(Some)
    }

    pub fn write(&self, path: &Path) -> Result<()> {
        write_atomic(path, |file| {
            let mut writer = BufWriter::new(file);
            serde_json::to_writer(&mut writer, self)?;
            writer.flush()?;
            Ok(())
        })
    }
}

pub fn default_path() -> Result<PathBuf> {
    let dir = xdg_base(
        env::var_os("XDG_DATA_HOME"),
        env::var_os("HOME"),
        ".local/share",
    )
    .context("HOME is not set")?;
    Ok(dir.join("browser/session.json"))
}

/// An XDG base directory; like an unset variable, an empty one selects the default under HOME.
pub(crate) fn xdg_base(
    value: Option<OsString>,
    home: Option<OsString>,
    home_relative: &str,
) -> Option<PathBuf> {
    value
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| home.map(|home| PathBuf::from(home).join(home_relative)))
}

pub(crate) fn favicon_path(session: &Path, key: &str) -> Option<PathBuf> {
    let valid_key = key.len() == 64 && key.bytes().all(|byte| byte.is_ascii_hexdigit());
    valid_key.then(|| {
        session
            .with_file_name("session-icons")
            .join(format!("{key}.png"))
    })
}

pub(crate) fn cache_favicon(session: &Path, png: &[u8]) -> Result<String> {
    let key = format!("{:x}", Sha256::digest(png));
    let path = favicon_path(session, &key).expect("SHA-256 produces 64 hex digits");
    if !path.try_exists()? {
        write_atomic(&path, |file| Ok(file.write_all(png)?))?;
    }
    Ok(key)
}

pub(crate) fn write_atomic(path: &Path, write: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
    let replace = || -> Result<()> {
        let parent = path.parent().context("path has no parent")?;
        fs::create_dir_all(parent)?;
        let mut temp = tempfile::NamedTempFile::new_in(parent)?;
        write(temp.as_file_mut())?;
        temp.as_file().sync_all()?;
        temp.persist(path).map_err(io::Error::from)?;
        File::open(parent)?.sync_all()?;
        Ok(())
    };
    replace().with_context(|| format!("write {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_xdg_variables_select_the_home_default() {
        let base = |value: Option<&str>, home: Option<&str>| {
            xdg_base(value.map(Into::into), home.map(Into::into), ".local/share")
        };
        assert_eq!(
            base(Some("/data"), Some("/h")),
            Some(PathBuf::from("/data"))
        );
        assert_eq!(
            base(Some(""), Some("/h")),
            Some(PathBuf::from("/h/.local/share"))
        );
        assert_eq!(
            base(None, Some("/h")),
            Some(PathBuf::from("/h/.local/share"))
        );
        assert_eq!(base(Some(""), None), None);
    }

    #[test]
    fn round_trips_window_state_and_replaces_the_previous_session() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("browser/session.json");
        assert_eq!(SessionFile::read(&path)?, None);
        const CUSTOM_COLOR: u32 = 0x00aabb;
        let panel = "research".to_owned();
        let tab = TabSession {
            id: 12,
            panel: panel.clone(),
            parent: Some(11),
            pinned: false,
            folded: false,
            keep_loaded: true,
            linked_pin: Some(9),
            container: Some("study".into()),
            custom_title: Some("Read later".into()),
            color: Some(CUSTOM_COLOR),
            url: "https://example.org/research".into(),
            title: "Research notes".into(),
            favicon_key: Some(cache_favicon(&path, b"icon contents")?),
            history: Some("AQID".into()),
        };
        let key = tab.favicon_key.as_deref().unwrap();
        assert_eq!(
            fs::read(favicon_path(&path, key).unwrap())?,
            b"icon contents"
        );
        assert!(favicon_path(&path, "../../session.json").is_none());
        assert!(favicon_path(&path, &"a".repeat(65)).is_none());
        assert!(favicon_path(&path, &"g".repeat(64)).is_none());
        let file = SessionFile {
            windows: vec![WindowSession {
                active_panel: panel.clone(),
                active_tab: Some(12),
                panels: vec![PanelSession {
                    id: panel,
                    active_tab: Some(12),
                    hidden: false,
                }],
                tabs: vec![tab],
            }],
        };
        file.write(&path)?;
        assert_eq!(SessionFile::read(&path)?, Some(file));
        let replacement = SessionFile { windows: vec![] };
        replacement.write(&path)?;
        assert_eq!(SessionFile::read(&path)?, Some(replacement));
        Ok(())
    }

    #[test]
    fn absent_unreadable_and_invalid_session_files_are_distinct() -> Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("session.json");
        assert_eq!(SessionFile::read(&path)?, None);

        let invalid = br#"{"windows":"not a list"}"#;
        fs::write(&path, invalid)?;
        let error = SessionFile::read(&path).unwrap_err();
        assert_eq!(error.to_string(), format!("decode {}", path.display()));
        let cause = error.downcast_ref::<serde_json::Error>().unwrap();
        assert_eq!(cause.classify(), serde_json::error::Category::Data);
        assert_eq!(fs::read(&path)?, invalid);

        let nested = path.join("session.json");
        let error = SessionFile::read(&nested).unwrap_err();
        assert_eq!(error.to_string(), format!("open {}", nested.display()));
        let cause = error.downcast_ref::<io::Error>().unwrap();
        assert_eq!(cause.kind(), io::ErrorKind::NotADirectory);
        Ok(())
    }

    #[test]
    fn truncated_session_does_not_restore_partial_windows() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("session.json");
        let truncated = br#"{"windows":[
            {"active_panel":"tabs","active_tab":null,"panels":[],"tabs":[]},
            {"active_panel":"research""#;
        fs::write(&path, truncated)?;

        let error = SessionFile::read(&path).unwrap_err();
        assert_eq!(error.to_string(), format!("decode {}", path.display()));
        let cause = error.downcast_ref::<serde_json::Error>().unwrap();
        assert_eq!(cause.classify(), serde_json::error::Category::Eof);
        assert_eq!(fs::read(&path)?, truncated);
        Ok(())
    }

    #[test]
    fn favicon_cache_reuses_identical_bytes_and_keeps_distinct_icons() -> Result<()> {
        use std::os::unix::fs::MetadataExt as _;

        let dir = tempfile::tempdir()?;
        let session = dir.path().join("session.json");
        let first = b"first favicon bytes";
        let second = b"second favicon bytes";
        let first_key = cache_favicon(&session, first)?;
        let first_path = favicon_path(&session, &first_key).unwrap();
        let original = File::open(&first_path)?;

        assert_eq!(cache_favicon(&session, first)?, first_key);
        assert_eq!(fs::metadata(&first_path)?.ino(), original.metadata()?.ino());
        let second_key = cache_favicon(&session, second)?;
        assert_ne!(second_key, first_key);
        assert_eq!(fs::read(&first_path)?, first);
        assert_eq!(
            fs::read(favicon_path(&session, &second_key).unwrap())?,
            second
        );
        assert_eq!(fs::read_dir(first_path.parent().unwrap())?.count(), 2);
        Ok(())
    }

    #[test]
    fn failed_session_replacement_cleans_up_and_can_be_retried() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("session.json");
        fs::create_dir(&path)?;
        let marker = path.join("keep");
        fs::write(&marker, "keep this directory intact")?;
        let session = SessionFile { windows: vec![] };

        let error = session.write(&path).unwrap_err();
        assert_eq!(error.to_string(), format!("write {}", path.display()));
        assert_eq!(fs::read_to_string(&marker)?, "keep this directory intact");
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);

        fs::remove_file(marker)?;
        fs::remove_dir(&path)?;
        session.write(&path)?;
        assert_eq!(SessionFile::read(&path)?, Some(session));
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        Ok(())
    }

    #[test]
    fn older_sessions_allow_unloading_by_default() -> Result<()> {
        let tab: TabSession = serde_json::from_str(
            r#"{"id":12,"panel":"tabs","url":"https://example.org/research","title":"Research"}"#,
        )?;
        assert!(!tab.keep_loaded);
        Ok(())
    }

    #[test]
    fn failed_write_leaves_the_previous_file_intact() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("session.json");
        fs::write(&path, "previous")?;
        let result = write_atomic(&path, |file| {
            file.write_all(b"partial")?;
            anyhow::bail!("interrupted serialization");
        });
        assert!(result.is_err());
        assert_eq!(fs::read_to_string(path)?, "previous");
        assert_eq!(fs::read_dir(dir.path())?.count(), 1);
        Ok(())
    }
}
