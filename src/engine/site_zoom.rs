//! Page zoom preferences keyed by the exact HTTP(S) hostname.

use std::{
    collections::BTreeMap,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use anyhow::{Context as _, Result};
use url::Url;

const MIN_LEVEL: f64 = 0.25;
const MAX_LEVEL: f64 = 5.0;

pub(super) fn default_level() -> f64 {
    crate::browser::style::text_scale().clamp(MIN_LEVEL, MAX_LEVEL)
}

pub(super) struct SiteZoom {
    path: Option<PathBuf>,
    levels: BTreeMap<String, f64>,
}

impl SiteZoom {
    pub(super) fn open() -> Result<Self> {
        Self::open_path(crate::session::default_path()?.with_file_name("site-zoom.json"))
    }

    fn open_path(path: PathBuf) -> Result<Self> {
        let levels = read_levels(&path)?;
        Ok(Self {
            path: Some(path),
            levels,
        })
    }

    pub(super) fn temporary() -> Self {
        Self {
            path: None,
            levels: BTreeMap::new(),
        }
    }

    pub(super) fn level(&self, uri: &str) -> f64 {
        parse_web_url(uri)
            .and_then(|url| self.levels.get(url.host_str()?).copied())
            .unwrap_or_else(default_level)
    }

    pub(super) fn remember(&mut self, uri: &str, level: f64) -> Result<()> {
        let Some(url) = parse_web_url(uri) else {
            return Ok(());
        };
        let Some(host) = url.host_str() else {
            return Ok(());
        };
        let level = normalize_level(level);
        let previous = self.levels.get(host).copied().unwrap_or_else(default_level);
        if previous == level {
            return Ok(());
        }

        let mut levels = self.levels.clone();
        if level == default_level() {
            levels.remove(host);
        } else {
            levels.insert(host.to_owned(), level);
        }
        if let Some(path) = &self.path {
            crate::session::write_atomic(path, |file| Ok(serde_json::to_writer(file, &levels)?))?;
        }
        self.levels = levels;
        Ok(())
    }
}

fn parse_web_url(uri: &str) -> Option<Url> {
    let url = Url::parse(uri).ok()?;
    matches!(url.scheme(), "http" | "https").then_some(url)
}

pub(super) fn normalize_level(level: f64) -> f64 {
    // Zooming back by the reciprocal multiplier can leave rounding residue.
    let default = default_level();
    if !level.is_finite() || (level - default).abs() <= 4.0 * f64::EPSILON {
        return default;
    }
    level.clamp(MIN_LEVEL, MAX_LEVEL)
}

fn read_levels(path: &Path) -> Result<BTreeMap<String, f64>> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(BTreeMap::new()),
        Err(error) => return Err(error).with_context(|| format!("Read {}", path.display())),
    };
    let mut levels: BTreeMap<String, f64> =
        serde_json::from_slice(&bytes).with_context(|| format!("Decode {}", path.display()))?;
    levels.retain(|_, level| {
        *level = normalize_level(*level);
        *level != default_level()
    });
    Ok(levels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt as _;

    const DEFAULT_LEVEL: f64 = 1.0;

    #[test]
    fn shares_only_the_canonical_http_hostname() -> Result<()> {
        let mut zoom = SiteZoom::temporary();
        zoom.remember("HTTP://ExAmPlE.test:8080/first", 1.5)?;
        assert_eq!(zoom.level("https://example.test:9000/second?q=x"), 1.5);
        assert_eq!(zoom.level("https://user@example.test"), 1.5);
        assert_eq!(zoom.level("https://sub.example.test"), DEFAULT_LEVEL);
        assert_eq!(zoom.level("https://example.test.evil.test"), DEFAULT_LEVEL);
        zoom.remember("https://bücher.test", 2.0)?;
        assert_eq!(zoom.level("http://xn--bcher-kva.test:8000"), 2.0);
        zoom.remember("http://[2001:0db8::1]:8080", 0.8)?;
        assert_eq!(zoom.level("https://[2001:db8::1]"), 0.8);
        Ok(())
    }

    #[test]
    fn ignores_non_http_and_invalid_uris() -> Result<()> {
        let mut zoom = SiteZoom::temporary();
        zoom.remember("https://example.test", 1.5)?;
        for uri in [
            "file://example.test/path",
            "ftp://example.test/path",
            "about:blank",
            "data:text/plain,hello",
            "blob:https://example.test/id",
            "not a URL",
        ] {
            zoom.remember(uri, 2.0)?;
            assert_eq!(zoom.level(uri), DEFAULT_LEVEL);
        }
        assert_eq!(zoom.level("https://example.test"), 1.5);
        Ok(())
    }

    #[test]
    fn round_trips_clamped_levels_and_forgets_defaults() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("profile/site-zoom.json");
        let first = "http://first.test";
        let second = "https://second.test";
        let mut zoom = SiteZoom::open_path(path.clone())?;
        zoom.remember(first, 12.0)?;
        zoom.remember(second, 0.1)?;
        let mut reopened = SiteZoom::open_path(path.clone())?;
        assert_eq!(reopened.level(first), MAX_LEVEL);
        assert_eq!(reopened.level(second), MIN_LEVEL);
        reopened.remember(first, 1.0 + f64::EPSILON)?;
        reopened.remember(second, f64::NAN)?;
        assert_eq!(fs::read_to_string(&path)?, "{}");
        let final_store = SiteZoom::open_path(path)?;
        assert_eq!(final_store.level(first), DEFAULT_LEVEL);
        assert_eq!(final_store.level(second), DEFAULT_LEVEL);
        Ok(())
    }

    #[test]
    fn persists_and_resets_idn_zoom_across_hostname_aliases() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("site-zoom.json");
        let unicode_uri = "https://bücher.test:8443/first";
        let ascii_uri = "http://xn--bcher-kva.test/second";
        let subdomain = "https://sub.xn--bcher-kva.test";
        let mut zoom = SiteZoom::open_path(path.clone())?;
        zoom.remember(unicode_uri, 1.75)?;
        zoom.remember(subdomain, 0.75)?;
        drop(zoom);

        let mut reopened = SiteZoom::open_path(path.clone())?;
        assert_eq!(reopened.level(ascii_uri), 1.75);
        assert_eq!(reopened.level(subdomain), 0.75);
        reopened.remember(ascii_uri, DEFAULT_LEVEL)?;
        drop(reopened);

        let final_store = SiteZoom::open_path(path)?;
        assert_eq!(final_store.level(unicode_uri), DEFAULT_LEVEL);
        assert_eq!(final_store.level(ascii_uri), DEFAULT_LEVEL);
        assert_eq!(final_store.level(subdomain), 0.75);
        Ok(())
    }

    #[test]
    fn normalizes_levels_loaded_from_disk() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("site-zoom.json");
        fs::write(&path, r#"{"first.test":9,"second.test":0,"third.test":1}"#)?;
        let zoom = SiteZoom::open_path(path.clone())?;
        assert_eq!(zoom.level("https://first.test"), MAX_LEVEL);
        assert_eq!(zoom.level("https://second.test"), MIN_LEVEL);
        assert_eq!(zoom.level("https://third.test"), DEFAULT_LEVEL);
        // A stored default is dropped, so the next save does not rewrite it.
        let mut zoom = zoom;
        zoom.remember("https://first.test", 2.0)?;
        let saved: BTreeMap<String, f64> = serde_json::from_slice(&fs::read(&path)?)?;
        assert_eq!(
            saved.keys().map(String::as_str).collect::<Vec<_>>(),
            ["first.test", "second.test"]
        );
        Ok(())
    }

    #[test]
    fn unchanged_preferences_do_not_create_or_replace_the_file() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("site-zoom.json");
        let mut zoom = SiteZoom::open_path(path.clone())?;
        zoom.remember("https://example.test", DEFAULT_LEVEL)?;
        zoom.remember("about:blank", 2.0)?;
        assert!(!path.exists());
        zoom.remember("https://example.test", 9.0)?;
        let original = fs::File::open(&path)?;
        zoom.remember("http://example.test:8080", 12.0)?;
        assert_eq!(original.metadata()?.ino(), fs::metadata(&path)?.ino());
        zoom.remember("https://example.test", 2.0)?;
        assert_ne!(original.metadata()?.ino(), fs::metadata(&path)?.ino());
        Ok(())
    }

    #[test]
    fn temporary_preferences_do_not_read_or_change_persisted_preferences() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("site-zoom.json");
        let uri = "https://example.test";
        let mut normal = SiteZoom::open_path(path.clone())?;
        normal.remember(uri, 2.0)?;
        let mut temporary = SiteZoom::temporary();
        assert_eq!(temporary.level(uri), DEFAULT_LEVEL);
        temporary.remember(uri, 3.0)?;
        assert_eq!(temporary.level(uri), 3.0);
        assert_eq!(SiteZoom::temporary().level(uri), DEFAULT_LEVEL);
        assert_eq!(SiteZoom::open_path(path)?.level(uri), 2.0);
        Ok(())
    }

    #[test]
    fn reports_decode_and_read_errors() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("site-zoom.json");
        fs::write(&path, "not json")?;
        assert!(SiteZoom::open_path(path.clone()).is_err());
        fs::remove_file(&path)?;
        fs::create_dir(&path)?;
        assert!(SiteZoom::open_path(path).is_err());
        Ok(())
    }

    #[test]
    fn failed_save_preserves_zoom_levels_until_a_retry_succeeds() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("site-zoom.json");
        let previous_file = dir.path().join("previous.json");
        let site = "https://example.test";
        let other = "https://other.test";
        let mut zoom = SiteZoom::open_path(path.clone())?;
        zoom.remember(site, 2.0)?;
        zoom.remember(other, 1.5)?;
        fs::rename(&path, &previous_file)?;
        fs::create_dir(&path)?;

        for rejected in [3.0, DEFAULT_LEVEL] {
            assert!(zoom.remember(site, rejected).is_err());
            assert_eq!(zoom.level(site), 2.0);
            assert_eq!(zoom.level(other), 1.5);
        }

        fs::remove_dir(&path)?;
        fs::rename(previous_file, &path)?;
        zoom.remember(site, DEFAULT_LEVEL)?;
        let reopened = SiteZoom::open_path(path)?;
        assert_eq!(zoom.level(site), DEFAULT_LEVEL);
        assert_eq!(reopened.level(site), DEFAULT_LEVEL);
        assert_eq!(reopened.level(other), 1.5);
        Ok(())
    }
}
