//! Persistent browsing history stored as append-only JSON Lines.
//!
//! Visit records have the form `{"t": <unix ms>, "url": "...", "title": "..."}`.
//! Imported visits can also have `t_us`, the original Unix time in microseconds.
//! Title changes append `{"t": <unix ms>, "url": "...", "title": "...", "kind": "title"}`;
//! readers fold each title record into the latest visit for its URL. Consecutive
//! visits to the same URL within 30 seconds merge into one visit to avoid reload
//! and redirect churn. `days` takes a function that supplies the local UTC
//! offset in seconds for each Unix timestamp in milliseconds.

#[path = "history_access.rs"]
pub mod access;

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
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

#[derive(Debug, Deserialize, Serialize)]
pub struct Record {
    #[serde(rename = "t")]
    pub timestamp_ms: i64,
    // Keep Firefox visits distinct even when they share a display millisecond.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t_us: Option<i64>,
    pub url: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
}

struct RankedVisit<'a> {
    count: usize,
    first_match: usize,
    latest: &'a Visit,
}

pub struct History {
    path: PathBuf,
    visits: Vec<Visit>,
    _access: File,
}

impl History {
    pub fn default_path() -> Result<PathBuf, String> {
        access::profile_history_path(std::env::var_os("XDG_DATA_HOME"), std::env::var_os("HOME"))
            .ok_or_else(|| "resolve default history path: HOME is not set".to_owned())
    }

    pub fn open(path: PathBuf) -> Result<Self, String> {
        let path = access::canonical_history_path(&path)
            .map_err(|error| format!("resolve history path {}: {error}", path.display()))?;
        let access = access::lock_history(&path, access::HistoryAccess::Browser)?;
        let file = OpenOptions::new()
            .create(true)
            .read(true)
            .append(true)
            .open(&path)
            .map_err(|error| format!("open history file {}: {error}", path.display()))?;
        let records = replay_history_records(&path, file, |error| {
            log::warn!("{error}; skipped");
            Ok(())
        })?;
        let visits = records.into_iter().map(Visit::from).collect();
        Ok(Self {
            path,
            visits,
            _access: access,
        })
    }

    pub fn record_visit(&mut self, url: &str, title: &str, at: SystemTime) -> Result<(), String> {
        if !is_recordable_url(url) {
            return Ok(());
        }
        let timestamp_ms = timestamp_ms(at)?;
        if self
            .visits
            .last()
            .is_some_and(|last| can_merge_visit(last, url, timestamp_ms))
        {
            return self.update_latest_title(url, title);
        }
        let record = Record {
            timestamp_ms,
            t_us: None,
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

    /// Updates a finished visit only. Titles reported during navigation
    /// belong to the upcoming visit, not a previous visit to the same URL.
    pub fn update_title(&mut self, url: &str, title: &str, loading: bool) -> Result<(), String> {
        if loading {
            return Ok(());
        }
        self.update_latest_title(url, title)
    }

    fn update_latest_title(&mut self, url: &str, title: &str) -> Result<(), String> {
        let Some(index) = self.visits.iter().rposition(|visit| visit.url == url) else {
            return Ok(());
        };
        if self.visits[index].title == title {
            return Ok(());
        }
        let timestamp_ms = self.visits[index].timestamp_ms;
        let record = Record {
            timestamp_ms,
            t_us: None,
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
        group_visits_by_day(visits, now_day, offset_at)
    }

    pub fn clear(&mut self) -> Result<(), String> {
        File::create(&self.path)
            .map_err(|error| format!("truncate history file {}: {error}", self.path.display()))?;
        self.visits.clear();
        Ok(())
    }

    pub fn suggestions(&self, prefix: &str, limit: usize) -> Vec<Visit> {
        let needle = prefix.to_lowercase();
        let mut by_url: HashMap<&str, RankedVisit<'_>> = HashMap::new();
        for (index, visit) in self.visits.iter().enumerate() {
            if !matches_suggestion(visit, &needle) {
                continue;
            }
            let rank = by_url.entry(&visit.url).or_insert(RankedVisit {
                count: 0,
                first_match: index,
                latest: visit,
            });
            rank.count += 1;
            if visit.timestamp_ms >= rank.latest.timestamp_ms {
                rank.latest = visit;
            }
        }
        let mut ranked: Vec<_> = by_url.into_values().collect();
        ranked.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| b.latest.timestamp_ms.cmp(&a.latest.timestamp_ms))
                .then_with(|| a.first_match.cmp(&b.first_match))
        });
        ranked
            .into_iter()
            .take(limit)
            .map(|rank| rank.latest.clone())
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

impl From<Record> for Visit {
    fn from(record: Record) -> Self {
        Self {
            timestamp_ms: record.timestamp_ms,
            url: record.url,
            title: record.title,
        }
    }
}

pub fn replay_history_records(
    path: &Path,
    file: File,
    mut on_invalid: impl FnMut(String) -> Result<(), String>,
) -> Result<Vec<Record>, String> {
    let mut visits = Vec::new();
    for (index, line) in BufReader::new(file).lines().enumerate() {
        let line_number = index + 1;
        let line = line.map_err(|error| {
            format!(
                "read history file {} line {line_number}: {error}",
                path.display()
            )
        })?;
        let result = serde_json::from_str::<Record>(&line)
            .map_err(|error| format!("malformed JSON: {error}"))
            .and_then(|record| apply_history_record(&mut visits, record));
        if let Err(error) = result {
            on_invalid(format!(
                "history {} line {line_number}: {error}",
                path.display()
            ))?;
        }
    }
    Ok(visits)
}

fn apply_history_record(visits: &mut Vec<Record>, record: Record) -> Result<(), String> {
    match record.kind.as_deref() {
        Some("title") => {
            let visit = visits
                .iter_mut()
                .rev()
                .find(|visit| visit.url == record.url)
                .ok_or_else(|| format!("title update has no visit for URL {:?}", record.url))?;
            visit.title = record.title;
        }
        None | Some("visit") => visits.push(record),
        kind => return Err(format!("unknown record kind {kind:?}")),
    }
    Ok(())
}

fn group_visits_by_day(
    visits: Vec<&Visit>,
    now_day: i64,
    offset_at: impl Fn(i64) -> i32,
) -> Vec<Day> {
    let mut days: Vec<Day> = Vec::new();
    for visit in visits {
        let day = local_day(visit.timestamp_ms, offset_at(visit.timestamp_ms));
        if days.last().is_none_or(|group| group.date_key != day) {
            days.push(Day {
                date_key: day,
                label: day_label(day, now_day),
                visits: Vec::new(),
            });
        }
        days.last_mut()
            .expect("group exists")
            .visits
            .push(visit.clone());
    }
    days
}

fn day_label(day: i64, now_day: i64) -> String {
    match now_day - day {
        0 => "Today".to_owned(),
        1 => "Yesterday".to_owned(),
        _ => format_day(day),
    }
}

fn is_recordable_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

fn can_merge_visit(last: &Visit, url: &str, timestamp_ms: i64) -> bool {
    last.url == url
        && timestamp_ms >= last.timestamp_ms
        && timestamp_ms - last.timestamp_ms <= MERGE_WINDOW_MS
}

fn matches_suggestion(visit: &Visit, needle: &str) -> bool {
    let scheme_free_url = visit
        .url
        .split_once("://")
        .map_or(visit.url.as_str(), |(_, rest)| rest);
    let normalized = scheme_free_url
        .strip_prefix("www.")
        .unwrap_or(scheme_free_url);
    normalized.to_lowercase().contains(needle) || visit.title.to_lowercase().contains(needle)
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
    const UNIX_EPOCH_FROM_MARCH_ORIGIN: i64 = 719_468;
    const YEARS_PER_CYCLE: i64 = 400;
    const DAYS_PER_CYCLE: i64 = 146_097;
    const DAYS_PER_COMMON_CENTURY: i64 = 36_524;
    const DAYS_PER_FOUR_COMMON_YEARS: i64 = 1_460;
    const DAYS_PER_COMMON_YEAR: i64 = 365;
    const DAYS_PER_FIVE_MONTH_BLOCK: i64 = 153;
    const MONTH_FORMULA_OFFSET: i64 = 2;

    let days_from_march_origin = days + UNIX_EPOCH_FROM_MARCH_ORIGIN;
    let cycle = days_from_march_origin.div_euclid(DAYS_PER_CYCLE);
    let day_in_cycle = days_from_march_origin - cycle * DAYS_PER_CYCLE;
    let year_in_cycle = (day_in_cycle - day_in_cycle / DAYS_PER_FOUR_COMMON_YEARS
        + day_in_cycle / DAYS_PER_COMMON_CENTURY
        - day_in_cycle / (DAYS_PER_CYCLE - 1))
        / DAYS_PER_COMMON_YEAR;
    let year = year_in_cycle + cycle * YEARS_PER_CYCLE;
    let day_in_year = day_in_cycle
        - (DAYS_PER_COMMON_YEAR * year_in_cycle + year_in_cycle / 4 - year_in_cycle / 100);
    let march_based_month = (5 * day_in_year + MONTH_FORMULA_OFFSET) / DAYS_PER_FIVE_MONTH_BLOCK;
    let date = day_in_year
        - (DAYS_PER_FIVE_MONTH_BLOCK * march_based_month + MONTH_FORMULA_OFFSET) / 5
        + 1;
    let month = march_based_month + if march_based_month < 10 { 3 } else { -9 };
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
    fn replay_applies_title_to_latest_visit_and_skips_unknown_records() {
        let temp = TempHistory::new();
        fs::write(
            &temp.path,
            concat!(
                "{\"t\":1000,\"url\":\"https://a\",\"title\":\"First\"}\n",
                "{\"t\":2000,\"url\":\"https://a\",\"title\":\"Second\",\"kind\":\"visit\"}\n",
                "{\"t\":3000,\"url\":\"https://a\",\"title\":\"Renamed\",\"kind\":\"title\"}\n",
                "{\"t\":4000,\"url\":\"https://b\",\"title\":\"Orphan\",\"kind\":\"title\"}\n",
                "{\"t\":5000,\"url\":\"https://c\",\"title\":\"Unknown\",\"kind\":\"other\"}\n",
            ),
        )
        .unwrap();
        let history = temp.open();
        assert_eq!(
            history
                .visits
                .iter()
                .map(|v| v.title.as_str())
                .collect::<Vec<_>>(),
            ["First", "Renamed"]
        );
    }

    #[test]
    fn replay_read_error_reports_path_and_line() {
        let temp = TempHistory::new();
        fs::write(&temp.path, b"{bad json}\n\xff\n").unwrap();
        let error = History::open(temp.path.clone())
            .err()
            .expect("invalid UTF-8 must fail");
        assert!(error.starts_with(&format!(
            "read history file {} line 2:",
            temp.path.display()
        )));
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
    fn records_only_http_urls_and_merges_title_changes() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        for url in ["", "about:blank", "file:///tmp/index.html", "HTTPS://a"] {
            history.record_visit(url, "Ignored", at(1_000_000)).unwrap();
        }
        history
            .record_visit("http://a", "Old", at(1_000_000))
            .unwrap();
        history
            .record_visit("http://a", "New", at(1_030_000))
            .unwrap();
        history
            .record_visit("http://a", "Separate", at(1_030_001))
            .unwrap();
        assert_eq!(
            temp.open()
                .visits
                .iter()
                .map(|v| (v.timestamp_ms, v.title.as_str()))
                .collect::<Vec<_>>(),
            [(1_000_000, "New"), (1_030_001, "Separate")]
        );
    }

    #[test]
    fn title_update_survives_reload() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        history
            .record_visit("https://a", "Old", at(1_000_000))
            .unwrap();
        history.update_title("https://a", "New", false).unwrap();
        assert_eq!(temp.open().visits[0].title, "New");
    }

    #[test]
    fn title_before_first_visit_is_not_recorded() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        history.update_title("https://a", "Early", true).unwrap();
        assert!(temp.open().visits.is_empty());
        history
            .record_visit("https://a", "Early", at(1_000_000))
            .unwrap();
        let reloaded = temp.open();
        assert_eq!(reloaded.visits.len(), 1);
        assert_eq!(reloaded.visits[0].title, "Early");
    }

    #[test]
    fn revisiting_a_url_keeps_the_previous_visit_title() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        history
            .record_visit("https://a", "First", at(1_000))
            .unwrap();
        history
            .record_visit("https://b", "Other", at(2_000))
            .unwrap();

        history.update_title("https://a", "", true).unwrap();
        history
            .update_title("https://a", "Second draft", true)
            .unwrap();
        assert_eq!(history.visits[0].title, "First");
        assert_eq!(temp.open().visits[0].title, "First");

        history
            .record_visit("https://a", "Second draft", at(3_000))
            .unwrap();
        history
            .update_title("https://a", "Second final", false)
            .unwrap();
        let expected = ["First", "Other", "Second final"];
        for visits in [&history.visits, &temp.open().visits] {
            assert_eq!(
                visits.iter().map(|v| v.title.as_str()).collect::<Vec<_>>(),
                expected
            );
        }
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
    fn suggestions_preserve_match_order_and_latest_title_on_ties() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        let visits = [
            ("https://a.test", "Unmatched", 0),
            ("https://b.test", "Match B", 1),
            ("https://a.test", "Match first A", 1),
            ("https://b.test", "Match latest B", 2),
            ("https://a.test", "Match latest A", 2),
            ("https://b.test", "Match final B", 2),
            ("https://a.test", "Match final A", 2),
        ];
        for (url, title, time) in visits {
            history.record_visit(url, title, at(time)).unwrap();
        }
        let results = history.suggestions("match ", 2);
        assert_eq!(
            results.iter().map(|v| v.title.as_str()).collect::<Vec<_>>(),
            ["Match final B", "Match final A"]
        );
        assert!(history.suggestions("https://", 5).is_empty());
    }

    #[test]
    fn civil_dates_cross_leap_centuries_and_support_large_years() {
        assert_eq!(format_day(0), "Thu 01 Jan 1970");
        assert_eq!(format_day(-1), "Wed 31 Dec 1969");
        assert_eq!(format_day(11_016), "Tue 29 Feb 2000");
        assert_eq!(format_day(-25_508), "Thu 01 Mar 1900");
        assert_eq!(civil_from_days(146_097_000), (401_970, 1, 1));
        assert_eq!(civil_from_days(-146_097_000), (-398_030, 1, 1));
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
