//! No-op history store for agent builds without the `history` feature.
//!
//! Nothing here touches the filesystem: no history file is created, read,
//! locked, or written. The type keeps the always-compiled call sites
//! (toolbar suggestions, visit recording) working with empty results.

use std::path::PathBuf;
use std::time::SystemTime;

/// Fallback profile root used only to name the (never created) history path.
fn profile_root() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from(".local/share"))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Visit {
    pub id: usize,
    pub timestamp_ms: i64,
    pub t_us: Option<i64>,
    pub url: String,
    pub title: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Day {
    pub date_key: i64,
    pub label: String,
    pub visits: Vec<Visit>,
    pub total_visits: Option<usize>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Record {
    pub timestamp_ms: i64,
    pub t_us: Option<i64>,
    pub url: String,
    pub title: String,
    pub kind: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Suggestions {
    pub autofill: Option<String>,
    pub visits: Vec<Visit>,
}

pub struct History;

impl History {
    pub fn default_path() -> Result<PathBuf, String> {
        Ok(profile_root().join("browser/history.jsonl"))
    }

    pub fn open(_path: PathBuf) -> Result<Self, String> {
        Ok(Self)
    }

    pub fn record_visit(
        &mut self,
        _url: &str,
        _title: &str,
        _at: SystemTime,
    ) -> Result<(), String> {
        Ok(())
    }

    pub fn update_title(&mut self, _url: &str, _title: &str, _loading: bool) -> Result<(), String> {
        Ok(())
    }

    pub fn days(
        &self,
        _filter: &str,
        _now: SystemTime,
        _offset_at: impl Fn(i64) -> i32,
    ) -> Vec<Day> {
        Vec::new()
    }

    pub fn clear(&mut self) -> Result<(), String> {
        Ok(())
    }

    pub fn suggestions(&self, _typed: &str, _limit: usize, _now: SystemTime) -> Suggestions {
        Suggestions::default()
    }
}

pub fn visit_host(url: &str) -> Option<String> {
    url::Url::parse(url).ok()?.host_str().map(str::to_owned)
}
