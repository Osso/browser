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
#[path = "history/panel.rs"]
mod panel;
#[path = "history/timeline.rs"]
mod timeline;

pub use panel::visit_host;

use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::FileExt;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const MERGE_WINDOW_MS: i64 = 30_000;
const MS_PER_DAY: i64 = 86_400_000;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Visit {
    #[serde(skip)]
    pub id: usize,
    #[serde(rename = "t")]
    pub timestamp_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t_us: Option<i64>,
    pub url: String,
    pub title: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Day {
    pub date_key: i64,
    pub label: String,
    pub visits: Vec<Visit>,
    pub total_visits: Option<usize>,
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

/// Firefox samples the 10 most recent visits of a URL for its frecency.
const FRECENCY_SAMPLE: usize = 10;

/// Per-URL visit statistics for address-bar ranking, kept up to date as
/// visits are recorded so a keystroke scans URLs, not every visit.
struct UrlStats {
    count: usize,
    first_seen: usize,
    /// Index of the URL's latest visit in `History::visits`.
    latest: usize,
    recent_ms: Vec<i64>,
    /// Lower-case `host/path` without scheme or `www.`, then the title.
    haystack: String,
}

impl UrlStats {
    fn new(index: usize) -> Self {
        Self {
            count: 0,
            first_seen: index,
            latest: index,
            // Start with half a sample; a URL with more visits needs only one growth.
            recent_ms: Vec::with_capacity(FRECENCY_SAMPLE.div_ceil(2)),
            haystack: String::new(),
        }
    }

    /// `latest_ms` is the time of the current latest visit, if any.
    fn add(&mut self, index: usize, at_ms: i64, latest_ms: Option<i64>) {
        self.count += 1;
        if latest_ms.is_none_or(|latest| at_ms >= latest) {
            self.latest = index;
        }
        if self.recent_ms.len() == FRECENCY_SAMPLE {
            if at_ms <= self.recent_ms[0] {
                return;
            }
            self.recent_ms.remove(0);
        }
        let index = self.recent_ms.partition_point(|&sample| sample <= at_ms);
        self.recent_ms.insert(index, at_ms);
    }

    /// Firefox matches every typed word against the URL or the title.
    fn matches(&self, words: &[&str]) -> bool {
        words.iter().all(|word| self.haystack.contains(word))
    }

    /// Firefox frecency without transition bonuses: the visit count times
    /// the average age points of the sampled recent visits.
    fn frecency(&self, now_ms: i64) -> u64 {
        let points: u64 = self
            .recent_ms
            .iter()
            .map(|&at| age_points(now_ms.saturating_sub(at)))
            .sum();
        (self.count as u64 * points).div_ceil(self.recent_ms.len().max(1) as u64)
    }
}

/// Updates URL statistics and returns the previous latest visit, if any.
fn index_visit(
    urls: &mut HashMap<String, UrlStats>,
    visits: &[Visit],
    index: usize,
    update_haystack: bool,
) -> Option<usize> {
    let visit = &visits[index];
    let stats = match urls.get_mut(&visit.url) {
        Some(stats) => stats,
        None => urls
            .entry(visit.url.clone())
            .or_insert_with(|| UrlStats::new(index)),
    };
    let previous = (stats.latest < index).then_some(stats.latest);
    let latest_ms = previous.map(|previous| visits[previous].timestamp_ms);
    stats.add(index, visit.timestamp_ms, latest_ms);
    if update_haystack && stats.latest == index {
        stats.haystack = suggestion_haystack(visit);
    }
    previous
}

/// Firefox's default frecency buckets: 4, 14, 31 and 90 days.
fn age_points(age_ms: i64) -> u64 {
    const DAY_MS: i64 = 86_400_000;
    match age_ms / DAY_MS {
        ..=4 => 100,
        5..=14 => 70,
        15..=31 => 50,
        32..=90 => 30,
        _ => 10,
    }
}

/// Address-bar results: an optional autofilled origin, then ranked visits.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Suggestions {
    pub autofill: Option<String>,
    pub visits: Vec<Visit>,
}

pub struct History {
    path: PathBuf,
    visits: Vec<Visit>,
    urls: HashMap<String, UrlStats>,
    timeline: timeline::Timeline,
    next_id: usize,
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
        let mut history = Self {
            path,
            visits: Vec::new(),
            urls: HashMap::new(),
            timeline: timeline::Timeline::default(),
            next_id: records.len(),
            _access: access,
        };
        history.visits = records
            .into_iter()
            .enumerate()
            .map(|(id, record)| Visit::from_record(id, record))
            .collect();
        history.rebuild_indexes();
        Ok(history)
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
        append_record(&self.path, &record)?;
        self.push_visit(Visit::from_record(self.next_id, record));
        self.next_id += 1;
        Ok(())
    }

    fn rebuild_indexes(&mut self) {
        self.urls.clear();
        // During replay, build each search key once after finding the latest visit.
        for index in 0..self.visits.len() {
            index_visit(&mut self.urls, &self.visits, index, false);
        }
        for stats in self.urls.values_mut() {
            stats.haystack = suggestion_haystack(&self.visits[stats.latest]);
        }
        self.timeline = timeline::Timeline::new(&self.visits, self.urls.len());
    }

    fn push_visit(&mut self, visit: Visit) {
        let index = self.visits.len();
        self.visits.push(visit);
        let previous = index_visit(&mut self.urls, &self.visits, index, true);
        self.timeline.insert_last(&self.visits, previous);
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
        let Some(stats) = self.urls.get_mut(url) else {
            return Ok(());
        };
        let visit = &mut self.visits[stats.latest];
        if visit.title == title {
            return Ok(());
        }
        let record = Record {
            timestamp_ms: visit.timestamp_ms,
            t_us: None,
            url: url.to_owned(),
            title: title.to_owned(),
            kind: Some("title".to_owned()),
        };
        append_record(&self.path, &record)?;
        visit.title = record.title;
        stats.haystack = suggestion_haystack(visit);
        self.timeline.update_title(stats.latest, title);
        Ok(())
    }

    pub fn days(&self, filter: &str, now: SystemTime, offset_at: impl Fn(i64) -> i32) -> Vec<Day> {
        self.page(filter, None, 0..usize::MAX, now, offset_at).0
    }

    pub fn clear(&mut self) -> Result<(), String> {
        File::create(&self.path)
            .map_err(|error| format!("truncate history file {}: {error}", self.path.display()))?;
        self.visits.clear();
        self.urls.clear();
        self.timeline = timeline::Timeline::default();
        Ok(())
    }

    /// Firefox-style results for typed text: the origin of the most frecent
    /// visited host that starts with the text, then matching URLs by frecency.
    pub fn suggestions(&self, typed: &str, limit: usize, now: SystemTime) -> Suggestions {
        if limit == 0 || self.urls.is_empty() {
            return Suggestions::default();
        }
        let now_ms = signed_timestamp_ms(now);
        let needle = typed.to_lowercase();
        let words: Vec<&str> = needle.split_whitespace().collect();
        let mut origin_scores = AutofillScores::for_query(&needle);
        // One extra candidate allows for the exact autofill URL being removed.
        let capacity = limit.saturating_add(usize::from(origin_scores.is_some()));
        let mut ranked = BinaryHeap::new();
        for url in self.urls.values().filter(|url| url.matches(&words)) {
            let score = url.frecency(now_ms);
            let latest = &self.visits[url.latest];
            if let Some(scores) = &mut origin_scores
                && url.haystack.starts_with(&needle)
            {
                scores.add(&latest.url, score);
            }
            let key = (
                Reverse(score),
                Reverse(latest.timestamp_ms),
                url.first_seen,
                url.latest,
            );
            if ranked.len() < capacity {
                ranked.push(key);
            } else if let Some(mut worst) = ranked.peek_mut()
                && key < *worst
            {
                *worst = key;
            }
        }
        let autofill = origin_scores.and_then(AutofillScores::best_origin);
        let mut ranked = ranked.into_vec();
        ranked.sort_unstable();
        let visits = ranked
            .into_iter()
            .filter(|&(.., index)| {
                autofill
                    .as_ref()
                    .is_none_or(|origin| self.visits[index].url != *origin)
            })
            .take(limit)
            .map(|(.., latest)| self.visits[latest].clone())
            .collect();
        Suggestions { autofill, visits }
    }
}

fn append_record(path: &Path, record: &Record) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .create(true)
        .read(true)
        .append(true)
        .open(path)
        .map_err(|error| format!("append history file {}: {error}", path.display()))?;
    let mut line = Vec::new();
    if needs_line_separator(&file)
        .map_err(|error| format!("read end of history file {}: {error}", path.display()))?
    {
        line.push(b'\n');
    }
    serde_json::to_writer(&mut line, record)
        .map_err(|error| format!("encode history record for {}: {error}", path.display()))?;
    line.push(b'\n');
    file.write_all(&line)
        .map_err(|error| format!("append history record to {}: {error}", path.display()))
}

#[derive(Default)]
struct AutofillScores<'a> {
    origins: HashMap<(&'a str, &'a str), u64>,
}

impl<'a> AutofillScores<'a> {
    /// Firefox autofills only a host prefix: one word with no path or spaces.
    fn for_query(needle: &str) -> Option<Self> {
        let eligible =
            !needle.is_empty() && !needle.contains(char::is_whitespace) && !needle.contains('/');
        eligible.then(Self::default)
    }

    fn add(&mut self, url: &'a str, score: u64) {
        if let Some((origin, host)) = origin_and_host(url) {
            *self.origins.entry((host, origin)).or_default() += score;
        }
    }

    /// The most frecent host wins, then its most frecent origin (scheme and port).
    fn best_origin(self) -> Option<String> {
        let mut hosts: HashMap<_, u64> = HashMap::new();
        for (&(host, _), &score) in &self.origins {
            *hosts.entry(host).or_default() += score;
        }
        let (best_host, _) = hosts
            .into_iter()
            .max_by_key(|&(host, score)| (score, Reverse(host)))?;
        let ((_, origin), _) = self
            .origins
            .into_iter()
            .filter(|((host, _), _)| *host == best_host)
            .max_by_key(|&((_, origin), score)| (score, Reverse(origin)))?;
        Some(format!("{origin}/"))
    }
}

fn needs_line_separator(file: &File) -> std::io::Result<bool> {
    let Some(last_offset) = file.metadata()?.len().checked_sub(1) else {
        return Ok(false);
    };
    let mut last_byte = [0];
    file.read_exact_at(&mut last_byte, last_offset)?;
    Ok(last_byte != *b"\n")
}

impl Visit {
    fn from_record(id: usize, record: Record) -> Self {
        Self {
            id,
            timestamp_ms: record.timestamp_ms,
            t_us: record.t_us,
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
    let mut latest_by_url = HashMap::new();
    let mut reader = BufReader::new(file);
    let mut line = Vec::new();
    let mut line_number = 0;
    loop {
        line.clear();
        line_number += 1;
        let bytes = reader.read_until(b'\n', &mut line).map_err(|error| {
            format!(
                "read history file {} line {line_number}: {error}",
                path.display()
            )
        })?;
        if bytes == 0 {
            break;
        }
        let result = match std::str::from_utf8(history_line_bytes(&line)) {
            Ok(line) => serde_json::from_str::<Record>(line)
                .map_err(|error| format!("malformed JSON: {error}")),
            // An interrupted append can end inside a character. This is a
            // truncated record, including after a subsequent newline append.
            Err(error) if error.error_len().is_none() => Err(format!("truncated UTF-8: {error}")),
            Err(error) => {
                return Err(format!(
                    "read history file {} line {line_number}: {error}",
                    path.display()
                ));
            }
        }
        .and_then(|record| apply_history_record(&mut visits, &mut latest_by_url, record));
        if let Err(error) = result {
            on_invalid(format!(
                "history {} line {line_number}: {error}",
                path.display()
            ))?;
        }
    }
    Ok(visits)
}

fn history_line_bytes(line: &[u8]) -> &[u8] {
    // Match BufRead::lines: remove LF and its preceding CR, if present.
    line.strip_suffix(b"\n")
        .map_or(line, |line| line.strip_suffix(b"\r").unwrap_or(line))
}

fn apply_history_record(
    visits: &mut Vec<Record>,
    latest_by_url: &mut HashMap<String, usize>,
    record: Record,
) -> Result<(), String> {
    match record.kind.as_deref() {
        Some("title") => {
            let &index = latest_by_url
                .get(&record.url)
                .ok_or_else(|| format!("title update has no visit for URL {:?}", record.url))?;
            visits[index].title = record.title;
        }
        None | Some("visit") => {
            let index = visits.len();
            if let Some(latest) = latest_by_url.get_mut(&record.url) {
                if record.timestamp_ms >= visits[*latest].timestamp_ms {
                    *latest = index;
                }
            } else {
                latest_by_url.insert(record.url.clone(), index);
            }
            visits.push(record);
        }
        kind => return Err(format!("unknown record kind {kind:?}")),
    }
    Ok(())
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
        && timestamp_ms <= last.timestamp_ms.saturating_add(MERGE_WINDOW_MS)
}

/// Split `scheme://host[:port]/...` into the origin and the lower-case host.
fn origin_and_host(url: &str) -> Option<(&str, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..end];
    let host = if authority.starts_with('[') {
        // An IPv6 host includes its brackets; only a colon after ']' starts a port.
        &authority[..=authority.find(']')?]
    } else {
        authority
            .split_once(':')
            .map_or(authority, |(host, _)| host)
    };
    (!host.is_empty()).then(|| (&url[..scheme.len() + 3 + end], host))
}

fn suggestion_haystack(visit: &Visit) -> String {
    let scheme_free_url = visit
        .url
        .split_once("://")
        .map_or(visit.url.as_str(), |(_, rest)| rest);
    let normalized = scheme_free_url
        .strip_prefix("www.")
        .unwrap_or(scheme_free_url);
    if normalized.is_ascii() && visit.title.is_ascii() {
        let mut combined = String::with_capacity(normalized.len() + 1 + visit.title.len());
        combined.push_str(normalized);
        combined.push('\n');
        combined.push_str(&visit.title);
        combined.make_ascii_lowercase();
        combined
    } else {
        format!(
            "{}\n{}",
            normalized.to_lowercase(),
            visit.title.to_lowercase()
        )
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
    let local_seconds = timestamp_ms.div_euclid(1000) + i64::from(offset_seconds);
    local_seconds.div_euclid(MS_PER_DAY / 1000)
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

#[cfg(all(test, target_os = "linux"))]
#[path = "history/invariant_fuzz.rs"]
mod invariant_fuzz;

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::Duration;

    static NEXT: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn autofill_origins_end_at_the_path_query_or_fragment_and_drop_the_port_from_hosts() {
        for (url, expected) in [
            ("https://a.test/path", Some(("https://a.test", "a.test"))),
            ("https://a.test?q=1", Some(("https://a.test", "a.test"))),
            ("https://a.test#top", Some(("https://a.test", "a.test"))),
            (
                "https://a.test:8443/x",
                Some(("https://a.test:8443", "a.test")),
            ),
            ("http://[::1]:80/x", Some(("http://[::1]:80", "[::1]"))),
            ("https:///path", None),
            ("https://:8080/", None),
            ("no-scheme.test", None),
        ] {
            assert_eq!(origin_and_host(url), expected, "{url}");
        }
    }

    #[test]
    fn frecency_samples_keep_the_newest_visits_in_time_order() {
        let mut stats = UrlStats::new(0);
        // Out-of-order times, then more visits than the sample holds.
        for (index, at_ms) in [50, 10, 30].into_iter().chain(100..110).enumerate() {
            stats.add(index, at_ms, None);
        }
        assert_eq!(stats.recent_ms, (100..110).collect::<Vec<_>>());
        // A visit older than every sample does not displace one.
        stats.add(13, 20, Some(109));
        assert_eq!(stats.recent_ms, (100..110).collect::<Vec<_>>());
        stats.add(14, 105, Some(109));
        assert_eq!(
            stats.recent_ms,
            [101, 102, 103, 104, 105, 105, 106, 107, 108, 109]
        );
        assert_eq!(stats.count, 15);
    }

    #[test]
    fn timestamps_before_the_epoch_are_negative() {
        let before = UNIX_EPOCH - Duration::from_millis(1500);
        assert_eq!(signed_timestamp_ms(before), -1500);
        assert_eq!(
            signed_timestamp_ms(UNIX_EPOCH + Duration::from_millis(7)),
            7
        );
    }

    #[test]
    fn age_points_use_firefox_bucket_cutoffs_in_whole_days() {
        const DAY_MS: i64 = 86_400_000;
        let last_ms_of = |day: i64| (day + 1) * DAY_MS - 1;
        let points: Vec<_> = [4, 5, 14, 15, 31, 32, 90, 91]
            .map(|day| (age_points(day * DAY_MS), age_points(last_ms_of(day))))
            .into();
        assert_eq!(
            points,
            [
                (100, 100),
                (70, 70),
                (70, 70),
                (50, 50),
                (50, 50),
                (30, 30),
                (30, 30),
                (10, 10)
            ]
        );
    }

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
    fn history_page_starts_newest_and_loads_older_matching_visits() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        for (time, url, title) in [
            (1000, "https://notes.test/older", "Older note"),
            (3000, "https://other.test/notes.test", "Other site"),
            (2000, "https://notes.test/newer", "Newer note"),
        ] {
            history.record_visit(url, title, at(time)).unwrap();
        }
        let (first, more) = history.page("notes.test", Some("notes.test"), 0..1, at(4000), |_| 0);
        assert!(more);
        assert_eq!(first[0].visits[0].title, "Newer note");
        let (next, more) = history.page("notes.test", Some("notes.test"), 1..2, at(4000), |_| 0);
        assert!(!more);
        assert_eq!(next[0].visits[0].title, "Older note");
    }

    #[test]
    fn text_search_pages_skip_nonmatches_without_reordering_ties() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        for (time, path, title) in [
            (5_000, "home", "Home"),
            (3_000, "first", "Atlas first tie"),
            (3_000, "second", "Atlas second tie"),
            (2_000, "other", "Other"),
            (1_000, "ATLAS-archive", "Archive"),
            (0, "old", "Old"),
        ] {
            let url = format!("https://notes.test/{path}");
            history.record_visit(&url, title, at(time)).unwrap();
        }
        let page = |range| {
            let (days, more) = history.page("aTlAs", None, range, at(6_000), |_| 0);
            let titles: Vec<_> = days
                .into_iter()
                .flat_map(|day| day.visits)
                .map(|visit| visit.title)
                .collect();
            (titles, more)
        };
        assert_eq!(page(0..1), (vec!["Atlas first tie".into()], true));
        assert_eq!(page(1..2), (vec!["Atlas second tie".into()], true));
        assert_eq!(page(2..3), (vec!["Archive".into()], false));
        assert_eq!(page(3..4), (vec![], false));
    }

    #[test]
    fn unfiltered_offsets_preserve_ties_and_boundary_day_counts() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        for (timestamp, title) in [
            (1000, "oldest"),
            (86_401_000, "first tie"),
            (86_401_000, "second tie"),
            (172_801_000, "newest"),
        ] {
            let path = title.replace(' ', "-");
            history
                .record_visit(&format!("https://notes.test/{path}"), title, at(timestamp))
                .unwrap();
        }
        let now = at(172_802_000);
        let (days, more) = history.page("", None, 1..4, now, |_| 0);
        assert!(!more);
        assert_eq!(
            days[0]
                .visits
                .iter()
                .map(|visit| visit.title.as_str())
                .collect::<Vec<_>>(),
            ["first tie", "second tie"]
        );
        assert_eq!(days[0].total_visits, Some(2));
        assert_eq!(days[1].visits[0].title, "oldest");
        assert_eq!(days[1].total_visits, None);
        assert_eq!(history.page("", None, 2..2, now, |_| 0), (vec![], true));
        assert_eq!(history.page("", None, 4..5, now, |_| 0), (vec![], false));
        assert_eq!(
            history.page("", None, usize::MAX..usize::MAX, now, |_| 0),
            (vec![], false)
        );
    }

    #[test]
    fn live_history_inserts_new_older_and_tied_visits_in_replay_order() {
        let temp = TempHistory::new();
        fs::write(
            &temp.path,
            r#"{"t":2000,"t_us":2000500,"url":"https://notes.test/imported","title":"imported"}"#,
        )
        .unwrap();
        let mut history = temp.open();
        for (time, title) in [
            (3000, "newest"),
            (1000, "older"),
            (2000, "first"),
            (2000, "second"),
        ] {
            history
                .record_visit(&format!("https://notes.test/{title}"), title, at(time))
                .unwrap();
        }
        let ordered_titles = |history: &History| {
            history
                .days("", at(4000), |_| 0)
                .into_iter()
                .flat_map(|day| day.visits)
                .map(|visit| visit.title)
                .collect::<Vec<_>>()
        };
        let expected = ["newest", "imported", "first", "second", "older"];
        assert_eq!(ordered_titles(&history), expected);
        drop(history);
        assert_eq!(ordered_titles(&temp.open()), expected);
    }

    #[test]
    fn reopened_history_orders_out_of_order_records_and_equal_timestamps() {
        let temp = TempHistory::new();
        fs::write(
            &temp.path,
            concat!(
                "{\"t\":3000,\"url\":\"https://notes.test/new\",\"title\":\"new\"}\n",
                "{\"t\":2000,\"url\":\"https://notes.test/first\",\"title\":\"first tie\"}\n",
                "{\"t\":1000,\"url\":\"https://notes.test/old\",\"title\":\"old\"}\n",
                "{\"t\":2000,\"url\":\"https://notes.test/second\",\"title\":\"second tie\"}\n",
            ),
        )
        .unwrap();
        let history = temp.open();
        let (first, more) = history.page("", None, 0..2, at(4000), |_| 0);
        assert!(more);
        assert_eq!(
            first[0]
                .visits
                .iter()
                .map(|v| v.title.as_str())
                .collect::<Vec<_>>(),
            ["new", "first tie"]
        );
        let (second, more) = history.page("", None, 2..4, at(4000), |_| 0);
        assert!(!more);
        assert_eq!(
            second[0]
                .visits
                .iter()
                .map(|v| v.title.as_str())
                .collect::<Vec<_>>(),
            ["second tie", "old"]
        );
    }

    #[test]
    fn reopening_repeated_history_urls_preserves_canonical_domain_matches() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        let names = [
            "https://NOTES.test:8443/a",
            "https://notes.test/b",
            "https://other.test/a",
            "https://",
        ];
        for round in 0..10 {
            for (index, url) in names.iter().enumerate() {
                history
                    .record_visit(
                        url,
                        &format!("Visit {round}-{index}"),
                        at((round * 4 + index as u64) * 31_000),
                    )
                    .unwrap();
            }
        }
        let query = |history: &History| {
            history.page("ignored", Some("notes.test"), 0..30, at(2_000_000), |_| 0)
        };
        let original = query(&history);
        assert_eq!(
            original.0.iter().map(|day| day.visits.len()).sum::<usize>(),
            20
        );
        assert_eq!(query(&temp.open()), original);
    }

    #[test]
    fn domain_filter_tracks_shared_hosts_across_ports_deletion_and_new_visits() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        for (time, url, title) in [
            (1000, "https://notes.test/a", "First"),
            (2000, "http://NOTES.test:8080/b", "Second"),
            (3000, "https://other.test/notes.test", "Other"),
            (4000, "https://notes.test/c", "Third"),
        ] {
            history.record_visit(url, title, at(time)).unwrap();
        }
        let matched = |history: &History| {
            history
                .page("ignored", Some("notes.test"), 0..10, at(6000), |_| 0)
                .0
                .into_iter()
                .flat_map(|day| day.visits)
                .collect::<Vec<_>>()
        };
        let visits = matched(&history);
        assert_eq!(
            visits.iter().map(|v| v.title.as_str()).collect::<Vec<_>>(),
            ["Third", "Second", "First"]
        );
        for domain in ["NOTES.test", "absent.test"] {
            assert_eq!(
                history.page("Third", Some(domain), 0..10, at(6000), |_| 0),
                (vec![], false)
            );
        }
        history.delete_visits(&visits).unwrap();
        assert!(matched(&history).is_empty());
        history
            .record_visit("https://notes.test/d", "New", at(5000))
            .unwrap();
        let visits = matched(&history);
        assert_eq!(visits.len(), 1);
        assert_eq!(visits[0].title, "New");
        drop(history);
        assert_eq!(
            matched(&temp.open())
                .iter()
                .map(|v| v.title.as_str())
                .collect::<Vec<_>>(),
            ["New"]
        );
    }

    #[test]
    fn domain_filter_uses_parsed_host_for_international_and_ipv6_urls() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        for (time, url, title) in [
            (1, "https://BÜCHER.test:8443/catalog", "International"),
            (2, "http://[2001:0db8::1]:8080/catalog", "IPv6"),
            (3, "https://other.test/xn--bcher-kva.test", "Unrelated"),
        ] {
            history.record_visit(url, title, at(time)).unwrap();
        }
        let check = |history: &History| {
            for (host, title) in [
                ("xn--bcher-kva.test", "International"),
                ("[2001:db8::1]", "IPv6"),
            ] {
                let (days, more) = history.page("", Some(host), 0..1, at(4), |_| 0);
                assert!(!more);
                assert_eq!(days[0].visits[0].title, title);
            }
        };
        check(&history);
        drop(history);
        check(&temp.open());
    }

    #[test]
    fn history_search_handles_ascii_unicode_and_updated_title_keys() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        history
            .record_visit("https://notes.test/atlas", "quiet atlas", at(1000))
            .unwrap();
        history
            .record_visit("https://notes.test/MÜNCHEN", "CAFÉ Guide", at(2000))
            .unwrap();
        let titles = |history: &History, query: &str| {
            history
                .days(query, at(3000), |_| 0)
                .into_iter()
                .flat_map(|day| day.visits)
                .map(|visit| visit.title)
                .collect::<Vec<_>>()
        };
        assert_eq!(titles(&history, "ATLAS"), ["quiet atlas"]);
        assert_eq!(titles(&history, "café"), ["CAFÉ Guide"]);
        assert_eq!(titles(&history, "münchen"), ["CAFÉ Guide"]);
        history
            .update_title("https://notes.test/atlas", "ÉTUDE", false)
            .unwrap();
        assert_eq!(titles(&history, "étude"), ["ÉTUDE"]);
        // Only the non-ASCII letter is uppercase.
        history
            .update_title("https://notes.test/atlas", "Été", false)
            .unwrap();
        assert_eq!(titles(&history, "été"), ["Été"]);
        history
            .update_title("https://notes.test/atlas", "plain text", false)
            .unwrap();
        assert_eq!(titles(&history, "PLAIN"), ["plain text"]);
        assert!(titles(&history, "étude").is_empty());
        drop(history);
        let reopened = temp.open();
        assert_eq!(titles(&reopened, "café"), ["CAFÉ Guide"]);
        assert_eq!(titles(&reopened, "PLAIN"), ["plain text"]);
    }

    #[test]
    fn repeated_url_search_survives_reopen_append_and_deletion() {
        let temp = TempHistory::new();
        let ascii = "https://notes.test/ATLAS";
        let unicode = "https://notes.test/MÜNCHEN";
        let mut history = temp.open();
        for (index, url) in [ascii, unicode, ascii, unicode, ascii, unicode]
            .into_iter()
            .enumerate()
        {
            history
                .record_visit(url, &format!("Page {index}"), at(index as u64 * 60_000))
                .unwrap();
        }
        drop(history);
        let mut history = temp.open();
        let matching = |history: &History, query| {
            history
                .days(query, at(600_000), |_| 0)
                .into_iter()
                .flat_map(|day| day.visits)
                .collect::<Vec<_>>()
        };
        let titles = |visits: &[Visit]| {
            visits
                .iter()
                .map(|visit| visit.title.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            titles(&matching(&history, "atlas")),
            ["Page 4", "Page 2", "Page 0"]
        );
        assert_eq!(
            titles(&matching(&history, "MÜNCHEN")),
            ["Page 5", "Page 3", "Page 1"]
        );
        history
            .record_visit(ascii, "New atlas title", at(360_000))
            .unwrap();
        history
            .record_visit("https://other.test/ATLAS", "Other atlas", at(420_000))
            .unwrap();
        assert_eq!(
            titles(&matching(&history, "new atlas title")),
            ["New atlas title"]
        );
        let (domain_days, more) =
            history.page("ignored", Some("notes.test"), 0..2, at(600_000), |_| 0);
        assert!(more);
        assert_eq!(
            titles(&domain_days[0].visits),
            ["New atlas title", "Page 5"]
        );
        let visits = matching(&history, "ATLAS");
        assert_eq!(
            titles(&visits),
            [
                "Other atlas",
                "New atlas title",
                "Page 4",
                "Page 2",
                "Page 0"
            ]
        );
        history.delete_visits(&visits[2..3]).unwrap();
        assert_eq!(
            titles(&matching(&history, "atlas")),
            ["Other atlas", "New atlas title", "Page 2", "Page 0"]
        );
        assert_eq!(
            titles(&matching(&history, "münchen")),
            ["Page 5", "Page 3", "Page 1"]
        );
    }

    #[test]
    fn extreme_millisecond_visits_keep_their_order_and_local_day_counts() {
        for (older, offset_seconds, local_day) in [
            (i64::MIN, -3600, -106_751_991_168),
            (i64::MAX - 1, 3600, 106_751_991_167),
        ] {
            let temp = TempHistory::new();
            let newer = older + 1;
            let row =
                |t| serde_json::json!({"t": t, "url": "https://clock.test/", "title": "Clock"});
            fs::write(&temp.path, format!("{}\n{}\n", row(older), row(newer))).unwrap();
            let history = temp.open();
            for (index, expected) in [newer, older].into_iter().enumerate() {
                let (days, more) =
                    history.page("", None, index..index + 1, UNIX_EPOCH, |_| offset_seconds);
                assert_eq!(days[0].date_key, local_day);
                assert_eq!(days[0].visits[0].timestamp_ms, expected);
                assert_eq!(days[0].total_visits, Some(2));
                assert_eq!(more, index == 0);
            }
        }
    }

    #[test]
    fn history_page_counts_a_local_day_across_a_midnight_rollback() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        const ROLLBACK_MS: i64 = 86_402_000;
        for (timestamp, title) in [
            (86_399_000, "Before first midnight"),
            (86_401_000, "After first midnight"),
            (86_403_000, "After rollback"),
            (90_001_000, "After second midnight"),
        ] {
            let url = format!("https://clock.test/{timestamp}");
            history.record_visit(&url, title, at(timestamp)).unwrap();
        }
        let offset = |timestamp| if timestamp < ROLLBACK_MS { 0 } else { -3_600 };
        let page = |range| history.page("", None, range, at(90_002_000), offset);

        // Each midnight separates visits with the same local date.
        let (days, more) = page(1..3);
        assert!(more);
        assert_eq!(days.len(), 2);
        assert_eq!((days[0].date_key, days[0].total_visits), (0, Some(2)));
        assert_eq!(days[0].visits[0].title, "After rollback");
        assert_eq!((days[1].date_key, days[1].total_visits), (1, Some(2)));
        assert_eq!(days[1].visits[0].title, "After first midnight");
    }

    #[test]
    fn history_pages_count_days_when_an_offset_jump_skips_local_midnight() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        const TRANSITION_MS: i64 = 86_000_000;
        for (timestamp, title) in [
            (85_000_000, "Earlier"),
            (85_999_000, "Before jump"),
            (86_001_000, "After jump"),
            (86_500_000, "Later"),
        ] {
            history
                .record_visit(
                    &format!("https://clock.test/{timestamp}"),
                    title,
                    at(timestamp),
                )
                .unwrap();
        }
        let offset = |timestamp| if timestamp < TRANSITION_MS { 0 } else { 3_600 };
        let page = |range| history.page("", None, range, at(86_501_000), offset);
        let (days, more) = page(1..3);
        assert!(more);
        assert_eq!(days.len(), 2);
        assert_eq!((days[0].date_key, days[0].total_visits), (1, Some(2)));
        assert_eq!(days[0].visits[0].title, "After jump");
        assert_eq!((days[1].date_key, days[1].total_visits), (0, Some(2)));
        assert_eq!(days[1].visits[0].title, "Before jump");
        let (last, more) = page(3..4);
        assert!(!more);
        assert_eq!((last[0].date_key, last[0].total_visits), (0, Some(2)));
        assert_eq!(last[0].visits[0].title, "Earlier");
    }

    #[test]
    fn imported_microseconds_keep_local_day_counts_across_page_boundaries() {
        let temp = TempHistory::new();
        // At UTC+01:00, local midnight is 3,600 seconds before the Unix epoch.
        let midnight_us = -3_600_000_000i64;
        let records = [
            (midnight_us + 999, "Newest"),
            (midnight_us - 999, "Oldest"),
            (midnight_us, "Midnight"),
            (midnight_us - 1, "Before midnight"),
        ];
        let mut file = File::create(&temp.path).unwrap();
        for (micros, title) in records {
            let record = serde_json::json!({
                "t": micros.div_euclid(1_000),
                "t_us": micros,
                "url": "https://clock.test/",
                "title": title,
            });
            writeln!(file, "{record}").unwrap();
        }
        drop(file);
        let history = temp.open();
        let page = |range| history.page("", None, range, UNIX_EPOCH, |_| 3_600);

        let (first, more) = page(0..1);
        assert!(more);
        assert_eq!(first[0].date_key, 0);
        assert_eq!(first[0].total_visits, Some(2));
        assert_eq!(first[0].visits[0].title, "Newest");

        let (middle, more) = page(1..3);
        assert!(more);
        assert_eq!(middle.len(), 2);
        for (day, (key, title)) in middle
            .iter()
            .zip([(0, "Midnight"), (-1, "Before midnight")])
        {
            assert_eq!(day.date_key, key);
            assert_eq!(day.total_visits, Some(2));
            assert_eq!(day.visits.len(), 1);
            assert_eq!(day.visits[0].title, title);
        }

        let (last, more) = page(3..5);
        assert!(!more);
        assert_eq!(last[0].date_key, -1);
        assert_eq!(last[0].total_visits, Some(2));
        assert_eq!(last[0].visits[0].title, "Oldest");
    }

    #[test]
    fn imported_visits_in_the_same_millisecond_remain_distinct_after_deletion() {
        let temp = TempHistory::new();
        fs::write(&temp.path, concat!(
            "{\"t\":500,\"t_us\":500100,\"url\":\"https://notes.test/a\",\"title\":\"First\"}\n",
            "{\"t\":500,\"t_us\":500900,\"url\":\"https://notes.test/a\",\"title\":\"Second\"}\n",
        )).unwrap();
        let mut history = temp.open();
        let (days, more) = history.page("", None, 0..1, at(1000), |_| 0);
        assert!(more);
        assert_eq!(days[0].visits[0].title, "Second");
        history.delete_visits(&days[0].visits).unwrap();
        let retained = temp.open();
        assert_eq!(retained.visits.len(), 1);
        assert_eq!(retained.visits[0].title, "First");
        assert_eq!(retained.visits[0].t_us, Some(500_100));
    }

    #[test]
    fn home_timeline_and_query_page_with_205000_visits() {
        use std::io::BufWriter;
        use std::time::Instant;

        let temp = TempHistory::new();
        let mut file = BufWriter::new(File::create(&temp.path).unwrap());
        for id in 0..205_000 {
            writeln!(
                file,
                "{{\"t\":{id},\"title\":\"Catalog {id}\",\"url\":\"https://notes.test/{id}\"}}"
            )
            .unwrap();
        }
        file.flush().unwrap();
        let start = Instant::now();
        let history = temp.open();
        let open_elapsed = start.elapsed();
        let start = Instant::now();
        let (first, more) = history.page("", None, 0..50, at(205_000), |_| 0);
        let first_elapsed = start.elapsed();
        assert!(more);
        assert_eq!(first[0].visits[0].title, "Catalog 204999");
        assert_eq!(first[0].visits.len(), 50);
        assert_eq!(first[0].total_visits, Some(205_000));
        let (second, more) = history.page("", None, 50..100, at(205_000), |_| 0);
        assert!(more);
        assert_eq!(second[0].visits[0].title, "Catalog 204949");
        let (last, more) = history.page("", None, 204_975..205_025, at(205_000), |_| 0);
        assert!(!more);
        assert_eq!(last.len(), 1);
        assert_eq!(last[0].total_visits, Some(205_000));
        assert!(
            last[0]
                .visits
                .iter()
                .map(|visit| visit.id)
                .eq((0..25).rev())
        );
        let start = Instant::now();
        let (filtered, more) = history.page("catalog 0", None, 0..50, at(205_000), |_| 0);
        let query_elapsed = start.elapsed();
        assert!(!more);
        assert_eq!(filtered[0].visits[0].title, "Catalog 0");
        eprintln!(
            "205,000 visits: open/index={open_elapsed:?}; first 50={first_elapsed:?}; full-text scan={query_elapsed:?}"
        );
    }

    #[test]
    fn deleting_latest_tied_visit_rebuilds_live_search_and_ranking() {
        let temp = TempHistory::new();
        fs::write(&temp.path, concat!(
            "{\"t\":1000,\"t_us\":1000001,\"url\":\"https://notes.test/a\",\"title\":\"First map\"}\n",
            "{\"t\":1000,\"t_us\":1000002,\"url\":\"https://notes.test/a\",\"title\":\"Second map\"}\n",
            "{\"t\":2000,\"url\":\"https://other.test/b\",\"title\":\"Other map\"}\n",
        )).unwrap();
        let mut history = temp.open();
        assert_eq!(
            history.suggestions("notes.test", 10, at(3000)).visits[0].title,
            "Second map"
        );
        let removed = history.visits[1].clone();
        history.delete_visits(&[removed]).unwrap();
        assert_eq!(
            history.suggestions("notes.test", 10, at(3000)).visits[0].title,
            "First map"
        );
        assert_eq!(
            history.page("second map", None, 0..10, at(3000), |_| 0),
            (Vec::new(), false)
        );
        let (days, _) = history.page("", Some("notes.test"), 0..10, at(3000), |_| 0);
        assert_eq!(days[0].visits[0].title, "First map");
        history
            .record_visit("https://notes.test/a", "Third map", at(40000))
            .unwrap();
        assert_eq!(
            history.suggestions("notes.test", 10, at(40001)).visits[0].title,
            "Third map"
        );
        assert_eq!(
            history
                .visits
                .iter()
                .map(|visit| visit.id)
                .collect::<Vec<_>>(),
            [0, 2, 3]
        );
    }

    #[test]
    fn deleting_stale_or_empty_selections_does_not_rewrite_history() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        for (time, title) in [(3000, "Latest"), (1000, "Removed"), (2000, "Middle")] {
            history
                .record_visit(&format!("https://notes.test/{time}"), title, at(time))
                .unwrap();
        }
        let stale = history.visits[1].clone();
        history.delete_visits(std::slice::from_ref(&stale)).unwrap();
        let before = fs::read(&temp.path).unwrap();
        let blocked = temp.dir.join("blocked");
        fs::create_dir(&blocked).unwrap();
        history.path = blocked;
        history.delete_visits(&[]).unwrap();
        history.delete_visits(&[stale]).unwrap();
        assert_eq!(
            history
                .visits
                .iter()
                .map(|visit| visit.id)
                .collect::<Vec<_>>(),
            [0, 2]
        );
        assert_eq!(fs::read(&temp.path).unwrap(), before);
    }

    #[test]
    fn deleting_a_large_selection_removes_only_matches_and_ignores_it_on_retry() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        for index in 0..70 {
            let url = format!("https://notes.test/{index}");
            history
                .record_visit(&url, &format!("Note {index}"), at(1000 + index))
                .unwrap();
        }
        let selected: Vec<_> = history
            .visits
            .iter()
            .filter(|visit| visit.id % 2 == 0)
            .cloned()
            .collect();
        assert_eq!(selected.len(), 35);
        history.delete_visits(&selected).unwrap();
        let remaining = |store: &History| {
            store
                .days("", at(3000), |_| 0)
                .into_iter()
                .flat_map(|day| day.visits)
                .map(|visit| visit.title)
                .collect::<Vec<_>>()
        };
        let expected: Vec<_> = (0..70)
            .rev()
            .filter(|index| index % 2 == 1)
            .map(|index| format!("Note {index}"))
            .collect();
        assert_eq!(remaining(&history), expected);
        let before = fs::read(&temp.path).unwrap();

        let blocked = temp.dir.join("blocked");
        fs::create_dir(&blocked).unwrap();
        history.path = blocked;
        history.delete_visits(&selected).unwrap();
        assert_eq!(remaining(&history), expected);
        assert_eq!(fs::read(&temp.path).unwrap(), before);
        drop(history);
        assert_eq!(remaining(&temp.open()), expected);
    }

    #[test]
    fn failed_history_rewrite_keeps_loaded_visits_and_indexes() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        history
            .record_visit("https://notes.test/a", "First", at(1000))
            .unwrap();
        history
            .record_visit("https://notes.test/b", "Second", at(2000))
            .unwrap();
        let selected = history.visits[0].clone();
        let before = history.page("first", None, 0..10, at(3000), |_| 0);
        let original = fs::read(&temp.path).unwrap();
        // A directory at the replacement path prevents the snapshot from being installed.
        let blocked = temp.dir.join("blocked");
        fs::create_dir(&blocked).unwrap();
        history.path = blocked;
        assert!(history.delete_visits(&[selected]).is_err());
        assert_eq!(history.visits.len(), 2);
        assert_eq!(history.page("first", None, 0..10, at(3000), |_| 0), before);
        assert_eq!(fs::read(&temp.path).unwrap(), original);
    }

    #[test]
    fn deleting_a_visit_then_a_site_keeps_other_visits_after_reopen() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        for (time, url, title) in [
            (1000, "https://notes.test/first", "Old"),
            (2000, "https://other.test/notes.test", "Keep"),
            (3000, "https://notes.test/first", "Newest"),
            (4000, "http://notes.test/second", "Other scheme"),
            (5000, "https://notes.test.more/extra", "Prefix match"),
        ] {
            history.record_visit(url, title, at(time)).unwrap();
        }
        history
            .update_title("https://notes.test/first", "New title", false)
            .unwrap();
        history.delete_visits(&[history.visits[0].clone()]).unwrap();
        let mut history = temp.open();
        let titles: Vec<_> = history
            .visits
            .iter()
            .map(|visit| visit.title.as_str())
            .collect();
        assert_eq!(
            titles,
            ["Keep", "New title", "Other scheme", "Prefix match"]
        );
        let selected = [history.visits[1].clone()];
        let mut cancelled = history.plan_site_deletion(&selected).unwrap();
        assert!(!cancelled.scan_batch(&history, 2));
        drop(cancelled);
        assert_eq!(temp.open().visits.len(), 4);

        let mut deletion = history.plan_site_deletion(&selected).unwrap();
        assert!(!deletion.scan_batch(&history, 2));
        assert!(deletion.scan_batch(&history, 2));
        deletion.commit(&mut history).unwrap();
        let reloaded = temp.open();
        let remaining: Vec<_> = reloaded
            .visits
            .iter()
            .map(|visit| visit.title.as_str())
            .collect();
        assert_eq!(remaining, ["Keep", "Other scheme"]);
        assert_eq!(fs::read_to_string(&temp.path).unwrap().lines().count(), 2);
    }

    #[test]
    fn deleting_many_sites_preserves_literal_prefixes_and_post_plan_visits() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        for i in 0..20 {
            let url = format!("https://site{i}.test/page");
            history
                .record_visit(&url, "Selected", at(i * 1000))
                .unwrap();
        }
        for (timestamp, url, title) in [
            (20000, "https://site1.test.more/page", "Covered site"),
            (
                21000,
                "https://site1.test.more-extra/page",
                "Covered prefix",
            ),
            (22000, "https://site1.test/other", "Other page"),
            (23000, "http://site1.test/page", "Other scheme"),
            (24000, "https://site20.test/page", "Other site"),
            (25000, "https://unrelated.test/site1.test", "Other path"),
        ] {
            history.record_visit(url, title, at(timestamp)).unwrap();
        }
        // Select the longer site first and select the shorter site twice via different URLs.
        let selected: Vec<_> = history.visits[..21]
            .iter()
            .rev()
            .chain([&history.visits[22]])
            .cloned()
            .collect();
        let mut deletion = history.plan_site_deletion(&selected).unwrap();
        drop(selected);
        assert!(!deletion.scan_batch(&history, 10));
        history
            .record_visit("https://site1.test/new", "New visit", at(30000))
            .unwrap();
        assert!(!deletion.scan_batch(&history, 10));
        assert!(deletion.scan_batch(&history, 10));
        deletion.commit(&mut history).unwrap();
        let remaining = temp.open();
        assert_eq!(
            remaining
                .visits
                .iter()
                .map(|visit| visit.title.as_str())
                .collect::<Vec<_>>(),
            ["Other scheme", "Other site", "Other path", "New visit"]
        );
    }

    #[test]
    fn site_deletion_resumes_after_visits_are_removed_between_batches() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        for (timestamp, url, title) in [
            (1000, "https://notes.test/first", "Already scanned"),
            (2000, "https://notes.test/second", "Removed before scan"),
            (3000, "https://other.test/", "Other site"),
            (4000, "https://notes.test/third", "Last planned match"),
        ] {
            history.record_visit(url, title, at(timestamp)).unwrap();
        }
        let removed = history.visits[..2].to_vec();
        let mut deletion = history.plan_site_deletion(&removed[..1]).unwrap();
        assert!(!deletion.scan_batch(&history, 1));
        history.delete_visits(&removed).unwrap();
        history
            .record_visit("https://notes.test/new", "Added later", at(5000))
            .unwrap();

        assert!(!deletion.scan_batch(&history, 0));
        assert!(!deletion.scan_batch(&history, 1));
        assert!(deletion.scan_batch(&history, 1));
        assert!(deletion.scan_batch(&history, 0));
        assert!(deletion.scan_batch(&history, 1));
        deletion.commit(&mut history).unwrap();
        drop(history);

        let reopened = temp.open();
        let remaining: Vec<_> = reopened
            .visits
            .iter()
            .map(|visit| visit.title.as_str())
            .collect();
        assert_eq!(remaining, ["Other site", "Added later"]);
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
                id: 0,
                t_us: None,
                timestamp_ms: 1_000_000,
                url: "https://example.com".into(),
                title: "Example".into()
            }]
        );
    }

    #[test]
    fn append_after_unterminated_history_line_survives_reopen() {
        let visit_a = r#"{"t":1,"url":"https://a","title":"A"}"#;
        for original in [visit_a.to_owned(), format!("{visit_a}\n{{\"t\":")] {
            let temp = TempHistory::new();
            fs::write(&temp.path, &original).unwrap();
            let mut history = temp.open();
            assert_eq!(fs::read_to_string(&temp.path).unwrap(), original);
            history.record_visit("https://b", "B", at(2)).unwrap();
            drop(history);

            let contents = fs::read_to_string(&temp.path).unwrap();
            assert!(contents.starts_with(&format!("{original}\n")));
            let reopened = temp.open();
            let titles: Vec<_> = reopened.visits.iter().map(|v| v.title.as_str()).collect();
            assert_eq!(titles, ["A", "B"]);
        }
    }

    #[test]
    fn append_after_a_terminated_line_adds_no_blank_line() {
        let visit_a = "{\"t\":1,\"url\":\"https://a\",\"title\":\"A\"}\n";
        let temp = TempHistory::new();
        fs::write(&temp.path, visit_a).unwrap();
        let mut history = temp.open();
        history.record_visit("https://b", "B", at(2)).unwrap();
        drop(history);
        let contents = fs::read_to_string(&temp.path).unwrap();
        let lines: Vec<_> = contents.lines().collect();
        assert_eq!(lines.len(), 2, "{contents:?}");
        assert_eq!(format!("{}\n", lines[0]), visit_a);
        assert!(lines[1].contains("https://b"));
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
    fn history_recovers_after_a_title_is_truncated_inside_a_utf8_character() {
        let temp = TempHistory::new();
        let mut data = b"{\"t\":1,\"url\":\"https://a.test/\",\"title\":\"First\"}\n".to_vec();
        let incomplete = "{\"t\":2,\"url\":\"https://b.test/\",\"title\":\"Caf\u{e9}".as_bytes();
        data.extend_from_slice(&incomplete[..incomplete.len() - 1]);
        fs::write(&temp.path, &data).unwrap();
        let mut history = temp.open();
        assert_eq!(history.visits.len(), 1);
        assert_eq!(history.visits[0].title, "First");
        history
            .record_visit("https://c.test/", "Third", at(3))
            .unwrap();
        drop(history);
        let reopened = temp.open();
        assert_eq!(
            reopened
                .visits
                .iter()
                .map(|visit| visit.title.as_str())
                .collect::<Vec<_>>(),
            ["First", "Third"]
        );
        let mut diagnostics = Vec::new();
        let records =
            replay_history_records(&temp.path, File::open(&temp.path).unwrap(), |error| {
                diagnostics.push(error);
                Ok(())
            })
            .unwrap();
        assert_eq!(records.len(), 2);
        assert_eq!(diagnostics.len(), 1);
        assert!(diagnostics[0].contains("line 2: truncated UTF-8"));
        assert!(replay_history_records(&temp.path, File::open(&temp.path).unwrap(), Err).is_err());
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
    fn replay_title_updates_last_visit_at_equal_timestamp() {
        let temp = TempHistory::new();
        fs::write(
            &temp.path,
            concat!(
                "{\"t\":1000,\"url\":\"https://a\",\"title\":\"First\"}\n",
                "{\"t\":1000,\"url\":\"https://b\",\"title\":\"Other\"}\n",
                "{\"t\":1000,\"url\":\"https://a\",\"title\":\"Second\"}\n",
                "{\"t\":500,\"url\":\"https://a\",\"title\":\"Older\"}\n",
                "{\"t\":2000,\"url\":\"https://a\",\"title\":\"Renamed\",\"kind\":\"title\"}\n",
            ),
        )
        .unwrap();
        let history = temp.open();
        assert_eq!(
            history
                .visits
                .iter()
                .map(|visit| (visit.timestamp_ms, visit.title.as_str()))
                .collect::<Vec<_>>(),
            [
                (1000, "First"),
                (1000, "Other"),
                (1000, "Renamed"),
                (500, "Older")
            ]
        );
    }

    #[test]
    fn replay_reuses_lines_without_changing_line_numbers_or_final_record() {
        let temp = TempHistory::new();
        let lines: [&[u8]; 4] = [
            "{\"t\":1000,\"url\":\"https://example.test/a\",\"title\":\"Café\"}\r\n".as_bytes(),
            b"{bad json}\r\n",
            // A record cut inside "é" stays a skipped truncated record with CRLF.
            b"{\"t\":1500,\"url\":\"https://example.test/c\",\"title\":\"Caf\xc3\r\n",
            b"{\"t\":2000,\"url\":\"https://example.test/b\",\"title\":\"Last\"}",
        ];
        fs::write(&temp.path, lines.concat()).unwrap();
        let mut errors = Vec::new();
        let records =
            replay_history_records(&temp.path, File::open(&temp.path).unwrap(), |error| {
                errors.push(error);
                Ok(())
            })
            .unwrap();
        assert_eq!(
            records
                .iter()
                .map(|record| record.title.as_str())
                .collect::<Vec<_>>(),
            ["Café", "Last"]
        );
        assert_eq!(errors.len(), 2);
        assert!(errors[0].starts_with(&format!(
            "history {} line 2: malformed JSON:",
            temp.path.display()
        )));
        assert!(
            errors[1].contains("line 3: truncated UTF-8"),
            "{}",
            errors[1]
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
    fn a_visit_at_the_epoch_does_not_merge_with_the_oldest_timestamp() {
        let temp = TempHistory::new();
        let url = "https://clock.test/";
        fs::write(
            &temp.path,
            serde_json::json!({"t": i64::MIN, "url": url, "title": "Old"}).to_string(),
        )
        .unwrap();
        temp.open().record_visit(url, "New", UNIX_EPOCH).unwrap();
        let history = temp.open();
        let visits: Vec<_> = history
            .visits
            .iter()
            .map(|visit| (visit.timestamp_ms, visit.title.as_str()))
            .collect();
        assert_eq!(visits, [(i64::MIN, "Old"), (0, "New")]);
    }

    #[test]
    fn oldest_timestamp_does_not_score_as_a_recent_visit() {
        let temp = TempHistory::new();
        let old = serde_json::json!({"t": i64::MIN, "url": "https://old.test/", "title": "Match"});
        let recent = serde_json::json!({"t": 0, "url": "https://recent.test/", "title": "Match"});
        fs::write(&temp.path, format!("{old}\n{old}\n{recent}\n")).unwrap();
        let result = temp.open().suggestions("match", 1, UNIX_EPOCH);
        assert_eq!(result.visits[0].url, "https://recent.test/");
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
        // A repeat visit in the same millisecond merges too.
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
    fn a_failed_visit_append_is_not_visible_and_can_be_retried() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        let now = at(3_000);
        let original = "https://archive.test/old";
        let pending = "https://notes.test/new";
        history.record_visit(original, "Saved", at(1_000)).unwrap();
        let before = fs::read(&temp.path).unwrap();
        let previous_file = temp.dir.join("previous.jsonl");
        fs::rename(&temp.path, &previous_file).unwrap();
        fs::create_dir(&temp.path).unwrap();

        assert!(history.record_visit(pending, "Draft", at(2_000)).is_err());
        let (days, more) = history.page("", None, 0..1, now, |_| 0);
        assert!(!more);
        assert_eq!(days[0].visits[0].url, original);
        assert!(history.days("Draft", now, |_| 0).is_empty());
        assert_eq!(history.suggestions("notes", 5, now), Suggestions::default());
        assert_eq!(fs::read(&previous_file).unwrap(), before);

        fs::remove_dir(&temp.path).unwrap();
        fs::rename(previous_file, &temp.path).unwrap();
        history.record_visit(pending, "Draft", at(2_000)).unwrap();
        drop(history);
        let reopened = temp.open();
        let days = reopened.days("", now, |_| 0);
        let urls: Vec<_> = days[0]
            .visits
            .iter()
            .map(|visit| visit.url.as_str())
            .collect();
        assert_eq!(urls, [pending, original]);
        assert_eq!(
            reopened.suggestions("notes", 5, now).visits[0].title,
            "Draft"
        );
    }

    #[test]
    fn failed_title_append_leaves_history_search_and_suggestions_unchanged() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        let url = "https://notes.test/page";
        let now = at(2_000);
        history
            .record_visit(url, "Original title", at(1_000))
            .unwrap();
        let original = fs::read(&temp.path).unwrap();
        let days = history.days("original title", now, |_| 0);
        let suggestions = history.suggestions("original title", 10, now);
        assert_eq!(days[0].visits[0].title, "Original title");
        assert_eq!(suggestions.visits[0].title, "Original title");

        let blocked = temp.dir.join("blocked");
        fs::create_dir(&blocked).unwrap();
        history.path = blocked;
        assert!(
            history
                .update_title(url, "Replacement title", false)
                .is_err()
        );

        assert_eq!(history.days("original title", now, |_| 0), days);
        assert_eq!(history.suggestions("original title", 10, now), suggestions);
        assert!(history.days("replacement title", now, |_| 0).is_empty());
        assert!(
            history
                .suggestions("replacement title", 10, now)
                .visits
                .is_empty()
        );
        assert_eq!(fs::read(&temp.path).unwrap(), original);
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
    fn title_update_after_clock_rollback_stays_on_the_same_visit_after_reopen() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        let url = "https://clock.test/";
        history.record_visit(url, "First", at(200_000)).unwrap();
        history.record_visit(url, "Second", at(100_000)).unwrap();
        history.update_title(url, "Final", false).unwrap();
        drop(history);
        let reopened = temp.open();
        let days = reopened.days("", at(300_000), |_| 0);
        let visits: Vec<_> = days[0]
            .visits
            .iter()
            .map(|v| (v.timestamp_ms, v.title.as_str()))
            .collect();
        assert_eq!(visits, [(200_000, "Final"), (100_000, "Second")]);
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
        let results = history.suggestions("alpha", 5, at(1_100_000)).visits;
        assert_eq!(
            results.iter().map(|v| v.url.as_str()).collect::<Vec<_>>(),
            ["https://www.alpha.test", "https://beta.test"]
        );
        assert!(
            history
                .suggestions("new", 0, at(1_100_000))
                .visits
                .is_empty()
        );
    }

    #[test]
    fn suggestion_score_ties_use_recency_then_first_visit_order_after_reload() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        for (title, timestamp) in [("Zebra", 2000), ("Alpha", 2000), ("Older", 1000)] {
            history
                .record_visit(
                    &format!("https://{title}.test/catalog"),
                    title,
                    at(timestamp),
                )
                .unwrap();
        }
        let ranked = |history: &History, limit| {
            history
                .suggestions("/catalog", limit, at(3000))
                .visits
                .into_iter()
                .map(|visit| visit.title)
                .collect::<Vec<_>>()
        };
        assert_eq!(ranked(&history, 3), ["Zebra", "Alpha", "Older"]);
        assert_eq!(ranked(&history, 1), ["Zebra"]);
        let mut history = temp.open();
        assert_eq!(ranked(&history, 2), ["Zebra", "Alpha"]);
        let visit = history.suggestions("/catalog", 1, at(3000)).visits;
        history.delete_visits(&visit).unwrap();
        assert_eq!(ranked(&history, 2), ["Alpha", "Older"]);
        assert_eq!(ranked(&temp.open(), 2), ["Alpha", "Older"]);
    }

    #[test]
    fn older_visits_appended_late_do_not_displace_recent_ranking_samples() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        let now = 110 * MS_PER_DAY as u64;
        for (name, count, days_ago) in [("atlas", 10, 1), ("atlas", 10, 100), ("birch", 4, 1)] {
            for minute in 0..count {
                let time = now - days_ago * MS_PER_DAY as u64 + minute * 60_000;
                history
                    .record_visit(&format!("https://{name}.test/catalog"), name, at(time))
                    .unwrap();
            }
        }
        let ranked_titles = |history: &History| {
            history
                .suggestions("/catalog", 2, at(now))
                .visits
                .into_iter()
                .map(|visit| visit.title)
                .collect::<Vec<_>>()
        };
        assert_eq!(ranked_titles(&history), ["atlas", "birch"]);
        drop(history);
        assert_eq!(ranked_titles(&temp.open()), ["atlas", "birch"]);
    }

    #[test]
    fn deleting_a_recent_visit_refills_the_frecency_sample_with_an_older_visit() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        let atlas = "https://atlas.test/catalog";
        let birch = "https://birch.test/catalog";
        let day = MS_PER_DAY as u64;
        let now = at(110 * day);
        history.record_visit(atlas, "Atlas", at(0)).unwrap();
        for (url, title, base) in [(birch, "Birch", 108 * day), (atlas, "Atlas", 109 * day)] {
            for minute in 0..10 {
                history
                    .record_visit(url, title, at(base + minute * 60_000))
                    .unwrap();
            }
        }
        let ranked = |store: &History| {
            store
                .suggestions("/catalog", 2, now)
                .visits
                .into_iter()
                .map(|visit| visit.url)
                .collect::<Vec<_>>()
        };
        // Atlas scores 1100: its old visit counts, but is outside the sample.
        assert_eq!(ranked(&history), [atlas, birch]);
        let removed = history
            .days("", now, |_| 0)
            .into_iter()
            .flat_map(|day| day.visits)
            .find(|visit| visit.url == atlas && visit.timestamp_ms == (109 * day) as i64)
            .unwrap();
        history.delete_visits(&[removed]).unwrap();
        // Atlas now scores 910 against Birch's 1000, despite being more recent.
        assert_eq!(ranked(&history), [birch, atlas]);
        drop(history);
        assert_eq!(ranked(&temp.open()), [birch, atlas]);
    }

    #[test]
    fn recent_visits_outrank_many_old_ones() {
        const MINUTE_MS: u64 = 60_000;
        const DAY_MS: u64 = 86_400_000;
        let temp = TempHistory::new();
        let mut history = temp.open();
        for minute in 0..20 {
            history
                .record_visit("https://old.test/global", "Old", at(minute * MINUTE_MS))
                .unwrap();
        }
        let now = 400 * DAY_MS;
        for minute in 0..3 {
            history
                .record_visit(
                    "https://new.test/global",
                    "New",
                    at(now - (10 - minute) * MINUTE_MS),
                )
                .unwrap();
        }
        let urls: Vec<_> = history
            .suggestions("/global", 5, at(now))
            .visits
            .into_iter()
            .map(|visit| visit.url)
            .collect();
        // 20 visits at 10 points (200) lose to 3 recent visits at 100 (300).
        assert_eq!(urls, ["https://new.test/global", "https://old.test/global"]);
    }

    #[test]
    fn autofill_picks_the_most_frecent_host_starting_with_the_text() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        // A busy page whose path mentions the word, on an unrelated host.
        for minute in 0..50 {
            history
                .record_visit(
                    "https://app.grafana.test/d/globalcomix-imgproxy?refresh=30s",
                    "Grafana",
                    at(minute * 60_000),
                )
                .unwrap();
        }
        for (url, minute) in [
            ("https://www.globalcomix.test/read/1", 60),
            ("https://www.globalcomix.test/", 61),
            ("https://globalnews.test/", 62),
            ("https://www.globalcomix.test/read/2", 63),
        ] {
            history
                .record_visit(url, "Page", at(minute * 60_000))
                .unwrap();
        }
        let now = at(64 * 60_000);
        let results = history.suggestions("Global", 3, now);
        assert_eq!(
            results.autofill.as_deref(),
            Some("https://www.globalcomix.test/")
        );
        assert!(
            results
                .visits
                .iter()
                .all(|visit| visit.url != "https://www.globalcomix.test/")
        );
        assert_eq!(
            history.suggestions("globaln", 3, now).autofill.as_deref(),
            Some("https://globalnews.test/")
        );
        // Each word matches the URL or title on its own, in any order.
        let words = history.suggestions("imgproxy grafana", 3, now).visits;
        assert_eq!(words.len(), 1);
        assert!(words[0].url.contains("globalcomix-imgproxy"));
        for typed in ["grafana test", "app.grafana.test/d", "comix", ""] {
            assert_eq!(history.suggestions(typed, 3, now).autofill, None, "{typed}");
        }
    }

    #[test]
    fn autofill_ranks_origins_by_all_their_pages() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        for (minute, address) in [
            "atlas.test:8101/one",
            "atlas.test:8101/two",
            "atlas.test:8101/three",
            "atlas.test:8102/one",
            "atlas.test:8102/one",
            "atlas-other.test/page",
            "atlas-other.test/page",
            "atlas-other.test/page",
            "atlas-other.test/page",
        ]
        .into_iter()
        .enumerate()
        {
            history
                .record_visit(
                    &format!("http://{address}"),
                    "Page",
                    at(minute as u64 * 60_000),
                )
                .unwrap();
        }
        // The five visits to atlas.test beat four to atlas-other.test; within
        // atlas.test, three pages on port 8101 beat two visits on port 8102.
        let result = history.suggestions("atlas", 3, at(600_000));
        assert_eq!(result.autofill.as_deref(), Some("http://atlas.test:8101/"));
        let ranked = result
            .visits
            .iter()
            .map(|visit| visit.url.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            ranked,
            [
                "http://atlas-other.test/page",
                "http://atlas.test:8102/one",
                "http://atlas.test:8101/three"
            ]
        );
        let multiword = history.suggestions("atlas page", 3, at(600_000));
        assert!(multiword.autofill.is_none());
        assert_eq!(multiword.visits, result.visits);
    }

    #[test]
    fn autofill_breaks_equal_host_and_origin_scores_by_string_order() {
        let mut scores = AutofillScores::for_query("atlas").unwrap();
        for url in [
            "https://atlas-b.test/page",
            "https://atlas-a.test:8102/page",
            "https://atlas-b.test/other",
            "http://atlas-a.test:8101/page",
        ] {
            scores.add(url, 100);
        }
        assert_eq!(
            scores.best_origin().as_deref(),
            Some("http://atlas-a.test:8101/")
        );
    }

    #[test]
    fn autofill_counts_each_ipv6_host_separately_across_ports() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        let mut minute = 0;
        for (authority, visits) in [
            ("[2001:db8::a]:8101", 3),
            ("[2001:db8::a]", 2),
            ("[2001:db8::b]:8103", 4),
        ] {
            for _ in 0..visits {
                minute += 1;
                history
                    .record_visit(
                        &format!("http://{authority}/page"),
                        "Sample",
                        at(minute * 60_000),
                    )
                    .unwrap();
            }
        }
        let matches = history.suggestions("[2001", 3, at(600_000));
        assert_eq!(
            matches.autofill.as_deref(),
            Some("http://[2001:db8::a]:8101/")
        );
    }

    #[test]
    fn suggestions_match_ascii_and_unicode_titles_and_paths() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        history
            .record_visit("https://www.notes.test/ARCHIVE", "Map OF Paris", at(1000))
            .unwrap();
        history
            .record_visit("https://notes.test/İstanbul", "ΟΣ", at(2000))
            .unwrap();
        history
            .record_visit("https://notes.test/school", "ÉCOLE Notes", at(2500))
            .unwrap();
        for (query, title) in [
            ("notes archive paris", "Map OF Paris"),
            ("i\u{0307}stanbul ος", "ΟΣ"),
            ("école", "ÉCOLE Notes"),
        ] {
            let result = history.suggestions(query, 10, at(3000));
            assert_eq!(result.visits.len(), 1);
            assert_eq!(result.visits[0].title, title);
        }
    }

    #[test]
    fn bounded_suggestions_keep_enough_results_after_excluding_autofill() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        for (timestamp, url, title) in [
            (1000, "https://atlas.test/", "Atlas home"),
            (2000, "https://atlas.test/z", "Z"),
            (2000, "https://atlas.test/a", "A"),
            (2000, "https://atlas.test/b", "B"),
            (40000, "https://atlas.test/", "Atlas home"),
        ] {
            history.record_visit(url, title, at(timestamp)).unwrap();
        }
        let titles = |results: Suggestions| {
            results
                .visits
                .into_iter()
                .map(|v| v.title)
                .collect::<Vec<_>>()
        };
        let result = history.suggestions("atlas", 2, at(50000));
        assert_eq!(result.autofill.as_deref(), Some("https://atlas.test/"));
        assert_eq!(titles(result), ["Z", "A"]);
        assert_eq!(
            titles(history.suggestions("atlas", usize::MAX, at(50000))),
            ["Z", "A", "B"]
        );
        assert_eq!(
            titles(history.suggestions("atlas.test/", 2, at(50000))),
            ["Atlas home", "Z"]
        );
    }

    #[test]
    fn zero_suggestions_disables_origin_autofill_and_page_matches() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        history
            .record_visit("https://atlas.example/catalog", "Atlas Catalog", at(1))
            .unwrap();
        let enabled = history.suggestions("atla", 2, at(2));
        assert_eq!(enabled.autofill.as_deref(), Some("https://atlas.example/"));
        assert_eq!(enabled.visits[0].title, "Atlas Catalog");
        let disabled = history.suggestions("atla", 0, at(2));
        assert!(disabled.autofill.is_none());
        assert!(disabled.visits.is_empty());
    }

    #[test]
    fn suggestions_score_every_visit_and_show_the_latest_title() {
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
            ("https://a.test", "Stale A", 1),
        ];
        for (url, title, time) in visits {
            history.record_visit(url, title, at(time)).unwrap();
        }
        let results = history.suggestions("match ", 2, at(3)).visits;
        assert_eq!(
            results.iter().map(|v| v.title.as_str()).collect::<Vec<_>>(),
            // a.test has five visits, b.test three; both match by latest title.
            ["Match final A", "Match final B"]
        );
        assert!(history.suggestions("stale ", 5, at(3)).visits.is_empty());
        assert!(history.suggestions("https://", 5, at(3)).visits.is_empty());
        // A word cannot span the end of the URL and the start of the title.
        assert!(history.suggestions("testmatch", 5, at(3)).visits.is_empty());
        drop(history);
        let reopened = temp.open();
        assert_eq!(reopened.suggestions("match ", 2, at(3)).visits, results);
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
    fn failed_clear_keeps_history_and_search_results() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        history
            .record_visit("https://notes.test/page", "Saved note", at(1_000))
            .unwrap();
        let now = at(2_000);
        let original = fs::read(&temp.path).unwrap();
        let (days, more) = history.page("", Some("notes.test"), 0..1, now, |_| 0);
        assert!(!more);
        assert_eq!(days[0].visits[0].title, "Saved note");
        let suggestions = history.suggestions("saved note", 5, now);
        assert_eq!(suggestions.visits[0].title, "Saved note");

        let blocked = temp.dir.join("blocked");
        fs::create_dir(&blocked).unwrap();
        history.path = blocked;
        assert!(history.clear().is_err());

        assert_eq!(
            history.page("", Some("notes.test"), 0..1, now, |_| 0),
            (days.clone(), false)
        );
        assert_eq!(history.days("saved note", now, |_| 0), days);
        assert_eq!(history.suggestions("saved note", 5, now), suggestions);
        assert_eq!(fs::read(&temp.path).unwrap(), original);
    }

    #[test]
    fn clearing_history_resets_search_and_does_not_reuse_active_deletion_ids() {
        let temp = TempHistory::new();
        let mut history = temp.open();
        let now = at(3_000);
        let old_url = "https://archive.test/old";
        history
            .record_visit(old_url, "Old visit", at(1_000))
            .unwrap();
        let stale = history.days("old visit", now, |_| 0)[0].visits.clone();
        assert_eq!(
            history.suggestions("archive", 5, now).autofill.as_deref(),
            Some("https://archive.test/")
        );
        let mut deletion = history.plan_site_deletion(&stale).unwrap();
        assert!(deletion.scan_batch(&history, 1));

        history.clear().unwrap();
        assert_eq!(fs::read_to_string(&temp.path).unwrap(), "");
        assert!(history.days("", now, |_| 0).is_empty());
        assert_eq!(
            history.page("", Some("archive.test"), 0..1, now, |_| 0),
            (vec![], false)
        );
        assert_eq!(
            history.suggestions("archive", 5, now),
            Suggestions::default()
        );
        assert!(temp.open().days("", now, |_| 0).is_empty());

        history
            .record_visit("https://archive.test/new", "New visit", at(2_000))
            .unwrap();
        assert!(deletion.scan_batch(&history, 1));
        deletion.commit(&mut history).unwrap();
        let reopened = temp.open();
        for store in [&history, &reopened] {
            assert!(store.days("old visit", now, |_| 0).is_empty());
            let (days, more) = store.page("", Some("archive.test"), 0..1, now, |_| 0);
            assert!(!more);
            assert_eq!(days[0].visits[0].title, "New visit");
            assert_eq!(
                store.suggestions("archive", 5, now).visits[0].title,
                "New visit"
            );
        }
    }
}
