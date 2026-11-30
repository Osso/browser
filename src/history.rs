//! Persistent browsing history stored as append-only JSON Lines.
//!
//! Visit records have the form `{"t": <unix ms>, "url": "...", "title": "..."}`.
//! Title changes append `{"t": <unix ms>, "url": "...", "title": "...", "kind": "title"}`;
//! readers fold each title record into the latest visit for its URL. Consecutive
//! visits to the same URL within 30 seconds merge into one visit to avoid reload
//! and redirect churn. `days` takes a function that supplies the local UTC
//! offset in seconds for each Unix timestamp in milliseconds.

use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

const MERGE_WINDOW_MS: i64 = 30_000;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Visit {
    #[serde(rename = "t")]
    pub timestamp_ms: i64,
    pub url: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Day {
    pub date_key: i64,
    pub label: String,
    pub visits: Vec<Visit>,
}

#[derive(Deserialize, Serialize)]
struct Record {
    #[serde(rename = "t")]
    timestamp_ms: i64,
    url: String,
    title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
}

pub struct History {
    path: PathBuf,
    visits: Vec<Visit>,
}

impl History {
    pub fn default_path() -> Result<PathBuf, String> {
        let data_dir = match std::env::var_os("XDG_DATA_HOME") {
            Some(path) if !path.is_empty() => PathBuf::from(path),
            _ => PathBuf::from(
                std::env::var_os("HOME")
                    .ok_or_else(|| "resolve default history path: HOME is not set".to_owned())?,
            )
            .join(".local/share"),
        };
        Ok(data_dir.join("browser/history.jsonl"))
    }

    pub fn open(path: PathBuf) -> Result<Self, String> {
        let parent = path.parent().filter(|p| !p.as_os_str().is_empty());
        if let Some(parent) = parent {
            fs::create_dir_all(parent).map_err(|error| {
                format!("create history directory {}: {error}", parent.display())
            })?;
        }
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(&path)
            .map_err(|error| format!("open history file {}: {error}", path.display()))?;

        let mut visits = Vec::new();
        for (index, line) in BufReader::new(file).lines().enumerate() {
            let line_number = index + 1;
            let line = line.map_err(|error| {
                format!(
                    "read history file {} line {line_number}: {error}",
                    path.display()
                )
            })?;
            match serde_json::from_str::<Record>(&line) {
                Ok(record) if record.kind.as_deref() == Some("title") => {
                    if let Some(visit) = visits
                        .iter_mut()
                        .rev()
                        .find(|v: &&mut Visit| v.url == record.url)
                    {
                        visit.title = record.title;
                    } else {
                        log::warn!(
                            "history {} line {}: title update has no visit for URL {:?}",
                            path.display(),
                            line_number,
                            record.url
                        );
                    }
                }
                Ok(record) if record.kind.is_none() || record.kind.as_deref() == Some("visit") => {
                    visits.push(Visit {
                        timestamp_ms: record.timestamp_ms,
                        url: record.url,
                        title: record.title,
                    });
                }
                Ok(record) => log::warn!(
                    "history {} line {}: unknown record kind {:?}; skipped",
                    path.display(),
                    line_number,
                    record.kind
                ),
                Err(error) => log::warn!(
                    "history {} line {}: malformed JSON; skipped: {error}",
                    path.display(),
                    line_number
                ),
            }
        }
        Ok(Self { path, visits })
    }

    pub fn record_visit(&mut self, url: &str, title: &str, at: SystemTime) -> Result<(), String> {
        if url.is_empty() || !(url.starts_with("http://") || url.starts_with("https://")) {
            return Ok(());
        }
        let timestamp_ms = timestamp_ms(at)?;
        if let Some(last) = self.visits.last_mut() {
            if last.url == url
                && timestamp_ms >= last.timestamp_ms
                && timestamp_ms - last.timestamp_ms <= MERGE_WINDOW_MS
            {
                if last.title != title {
                    self.update_title(url, title)?;
                }
                return Ok(());
            }
        }
        let record = Record {
            timestamp_ms,
            url: url.to_owned(),
            title: title.to_owned(),
            kind: None,
        };
        self.append_record(&record)?;
        self.visits.push(Visit {
            timestamp_ms,
            url: url.to_owned(),
            title: title.to_owned(),
        });
        Ok(())
    }

    /// Renames the URL's latest visit. A page reports its title before its
    /// load finishes, when [`History::record_visit`] has not run yet; that
    /// title arrives with the visit instead, so there is nothing to update.
    pub fn update_title(&mut self, url: &str, title: &str) -> Result<(), String> {
        let Some(index) = self.visits.iter().rposition(|visit| visit.url == url) else {
            return Ok(());
        };
        if self.visits[index].title == title {
            return Ok(());
        }
        let timestamp_ms = self.visits[index].timestamp_ms;
        let record = Record {
            timestamp_ms,
            url: url.to_owned(),
            title: title.to_owned(),
            kind: Some("title".to_owned()),
        };
        self.append_record(&record)?;
        self.visits[index].title = title.to_owned();
        Ok(())
    }

    pub fn days(&self, filter: &str, now: SystemTime, offset_at: impl Fn(i64) -> i32) -> Vec<Day> {
        let now_ms = signed_timestamp_ms(now);
        let now_day = local_day(now_ms, offset_at(now_ms));
        let needle = filter.to_lowercase();
        let mut visits: Vec<&Visit> = self
            .visits
            .iter()
            .filter(|visit| {
                needle.is_empty()
                    || visit.title.to_lowercase().contains(&needle)
                    || visit.url.to_lowercase().contains(&needle)
            })
            .collect();
        visits.sort_by_key(|visit| std::cmp::Reverse(visit.timestamp_ms));
        let mut days: Vec<Day> = Vec::new();
        for visit in visits {
            let day = local_day(visit.timestamp_ms, offset_at(visit.timestamp_ms));
            let label = match now_day - day {
                0 => "Today".to_owned(),
                1 => "Yesterday".to_owned(),
                _ => format_day(day),
            };
            if days.last().is_none_or(|group| group.date_key != day) {
                days.push(Day {
                    date_key: day,
                    label,
                    visits: Vec::new(),
                });
            }
            days.last_mut()
                .expect("group was just created")
                .visits
                .push(visit.clone());
        }
        days
    }

    pub fn clear(&mut self) -> Result<(), String> {
        File::create(&self.path)
            .map_err(|error| format!("truncate history file {}: {error}", self.path.display()))?;
        self.visits.clear();
        Ok(())
    }

    pub fn suggestions(&self, prefix: &str, limit: usize) -> Vec<Visit> {
        let needle = prefix.to_lowercase();
        let mut ranked: Vec<(String, usize, i64, Visit)> = Vec::new();
        for visit in &self.visits {
            let normalized = visit
                .url
                .split_once("://")
                .map_or(visit.url.as_str(), |(_, rest)| rest)
                .strip_prefix("www.")
                .unwrap_or_else(|| {
                    visit
                        .url
                        .split_once("://")
                        .map_or(visit.url.as_str(), |(_, rest)| rest)
                });
            if !normalized.to_lowercase().contains(&needle)
                && !visit.title.to_lowercase().contains(&needle)
            {
                continue;
            }
            if let Some((_, count, latest, best)) =
                ranked.iter_mut().find(|(url, _, _, _)| url == &visit.url)
            {
                *count += 1;
                if visit.timestamp_ms >= *latest {
                    *latest = visit.timestamp_ms;
                    *best = visit.clone();
                }
            } else {
                ranked.push((visit.url.clone(), 1, visit.timestamp_ms, visit.clone()));
            }
        }
        ranked.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.cmp(&a.2)));
        ranked
            .into_iter()
            .take(limit)
            .map(|(_, _, _, visit)| visit)
            .collect()
    }

    fn append_record(&self, record: &Record) -> Result<(), String> {
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .map_err(|error| format!("append history file {}: {error}", self.path.display()))?;
        serde_json::to_writer(&mut file, record).map_err(|error| {
            format!("encode history record for {}: {error}", self.path.display())
        })?;
        file.write_all(b"\n").map_err(|error| {
            format!(
                "append newline to history file {}: {error}",
                self.path.display()
            )
        })?;
        file.flush()
            .map_err(|error| format!("flush history file {}: {error}", self.path.display()))
    }
}

fn timestamp_ms(time: SystemTime) -> Result<i64, String> {
    let duration = time
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("convert time to Unix timestamp: {error}"))?;
    i64::try_from(duration.as_millis())
        .map_err(|error| format!("convert time to Unix milliseconds: {error}"))
}

fn signed_timestamp_ms(time: SystemTime) -> i64 {
    match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => i64::try_from(duration.as_millis()).unwrap_or(i64::MAX),
        Err(error) => -i64::try_from(error.duration().as_millis()).unwrap_or(i64::MAX),
    }
}

fn local_day(timestamp_ms: i64, offset_seconds: i32) -> i64 {
    (timestamp_ms + i64::from(offset_seconds) * 1000).div_euclid(86_400_000)
}

fn format_day(day: i64) -> String {
    let (year, month, date) = civil_from_days(day);
    let weekday = (day + 4).rem_euclid(7) as usize;
    const WEEKDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!(
        "{} {:02} {} {}",
        WEEKDAYS[weekday],
        date,
        MONTHS[(month - 1) as usize],
        year
    )
}

// Gregorian civil date from days since 1970-01-01.
fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let date = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    (year + i64::from(month <= 2), month, date)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    static NEXT: AtomicU64 = AtomicU64::new(0);

    struct TempHistory {
        dir: PathBuf,
        path: PathBuf,
    }
    impl TempHistory {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!(
                "browser-history-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&dir).unwrap();
            let path = dir.join("history.jsonl");
            Self { dir, path }
        }
        fn open(&self) -> History {
            History::open(self.path.clone()).unwrap()
        }
    }
    impl Drop for TempHistory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
    fn at(ms: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_millis(ms)
    }

    #[test]
    fn record_load_round_trip() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        history
            .record_visit("https://example.com", "Example", at(1_000_000))
            .unwrap();
        let loaded = temp.open();
        assert_eq!(
            loaded.visits,
            vec![Visit {
                timestamp_ms: 1_000_000,
                url: "https://example.com".into(),
                title: "Example".into()
            }]
        );
    }

    #[test]
    fn malformed_line_is_skipped_and_logged() {
        let temp = TempHistory::new();
        fs::write(
            &temp.path,
            "{bad json}\n{\"t\":1000,\"url\":\"https://ok\",\"title\":\"OK\"}\n",
        )
        .unwrap();
        assert_eq!(temp.open().visits.len(), 1);
    }

    #[test]
    fn merges_only_consecutive_visits_within_thirty_seconds() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        history
            .record_visit("https://a", "A", at(1_000_000))
            .unwrap();
        history
            .record_visit("https://a", "A", at(1_030_000))
            .unwrap();
        history
            .record_visit("https://b", "B", at(1_031_000))
            .unwrap();
        history
            .record_visit("https://a", "A", at(1_032_000))
            .unwrap();
        assert_eq!(history.visits.len(), 3);
    }

    #[test]
    fn title_update_survives_reload() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        history
            .record_visit("https://a", "Old", at(1_000_000))
            .unwrap();
        history.update_title("https://a", "New").unwrap();
        assert_eq!(temp.open().visits[0].title, "New");
    }

    #[test]
    fn title_before_first_visit_is_not_recorded() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        history.update_title("https://a", "Early").unwrap();
        assert!(temp.open().visits.is_empty());
        history
            .record_visit("https://a", "Early", at(1_000_000))
            .unwrap();
        let reloaded = temp.open();
        assert_eq!(reloaded.visits.len(), 1);
        assert_eq!(reloaded.visits[0].title, "Early");
    }

    #[test]
    fn groups_days_with_fixed_offset_and_labels() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        let now = at(1_795_996_800_000); // 2026-11-30 00:00 UTC
        history
            .record_visit("https://today", "Today", now + Duration::from_secs(3600))
            .unwrap();
        history
            .record_visit(
                "https://yesterday",
                "Yesterday",
                now - Duration::from_secs(3600),
            )
            .unwrap();
        history
            .record_visit(
                "https://older",
                "Older",
                now - Duration::from_secs(2 * 86_400),
            )
            .unwrap();
        let days = history.days("", now, |_| 0);
        assert_eq!(
            days.iter().map(|d| d.label.as_str()).collect::<Vec<_>>(),
            ["Today", "Yesterday", "Sat 28 Nov 2026"]
        );
    }

    #[test]
    fn groups_days_across_spring_dst_transition() {
        use chrono::{TimeZone, Utc};

        let utc = |day, hour, minute| {
            SystemTime::from(Utc.with_ymd_and_hms(2026, 3, day, hour, minute, 0).unwrap())
        };
        // Chicago changes from UTC-6 to UTC-5 at 08:00 UTC on March 8.
        let transition = signed_timestamp_ms(utc(8, 8, 0));
        let chicago_offset = |timestamp_ms| {
            if timestamp_ms < transition {
                -6 * 3600
            } else {
                -5 * 3600
            }
        };
        let temp = TempHistory::new();
        let mut history = temp.open();
        history
            .record_visit("https://before", "Before", utc(8, 5, 30))
            .unwrap(); // March 7, 23:30 CST
        history
            .record_visit("https://after", "After", utc(8, 8, 5))
            .unwrap(); // March 8, 03:05 CDT
        history
            .record_visit("https://next", "Next", utc(9, 5, 30))
            .unwrap(); // March 9, 00:30 CDT

        let days = history.days("", utc(9, 5, 40), chicago_offset);
        let labels_and_urls: Vec<_> = days
            .iter()
            .map(|day| (day.label.as_str(), day.visits[0].url.as_str()))
            .collect();
        assert_eq!(
            labels_and_urls,
            [
                ("Today", "https://next"),
                ("Yesterday", "https://after"),
                ("Sat 07 Mar 2026", "https://before"),
            ]
        );
        assert_eq!(days[0].date_key - days[1].date_key, 1);
        assert_eq!(days[1].date_key - days[2].date_key, 1);
    }

    #[test]
    fn filter_matches_title_and_url_case_insensitively() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        history
            .record_visit("https://example.com", "Manga Reader", at(1_000_000))
            .unwrap();
        history
            .record_visit("https://other.test", "Other", at(1_040_000))
            .unwrap();
        assert_eq!(
            history
                .days("MANGA", at(1_050_000), |_| 0)
                .iter()
                .map(|d| d.visits.len())
                .sum::<usize>(),
            1
        );
        assert_eq!(
            history
                .days("EXAMPLE", at(1_050_000), |_| 0)
                .iter()
                .map(|d| d.visits.len())
                .sum::<usize>(),
            1
        );
    }

    #[test]
    fn suggestions_rank_by_count_then_recency() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        history
            .record_visit("https://www.alpha.test", "Alpha", at(1_000_000))
            .unwrap();
        history
            .record_visit("https://beta.test", "Alpha beta", at(1_040_000))
            .unwrap();
        history
            .record_visit("https://www.alpha.test", "Alpha", at(1_050_000))
            .unwrap();
        history
            .record_visit("https://new.test", "New", at(1_090_000))
            .unwrap();
        let results = history.suggestions("alpha", 5);
        assert_eq!(
            results.iter().map(|v| v.url.as_str()).collect::<Vec<_>>(),
            ["https://www.alpha.test", "https://beta.test"]
        );
        assert_eq!(history.suggestions("new", 0).len(), 0);
    }

    #[test]
    fn clear_truncates_file_and_memory() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        history
            .record_visit("https://a", "A", at(1_000_000))
            .unwrap();
        history.clear().unwrap();
        assert!(history.visits.is_empty());
        assert_eq!(fs::read_to_string(&temp.path).unwrap(), "");
        assert!(temp.open().visits.is_empty());
    }
}
