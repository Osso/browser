//! Queries and deletes visits selected in the history panel.

use std::collections::HashSet;
use std::io::{BufWriter, Write};
use std::ops::Range;
use std::path::Path;
use std::sync::LazyLock;
use std::time::SystemTime;

use regex::Regex;

use super::{Day, History, MS_PER_DAY, Visit, day_label, local_day, signed_timestamp_ms};

impl History {
    pub fn page(
        &self,
        filter: &str,
        domain: Option<&str>,
        range: Range<usize>,
        now: SystemTime,
        offset_at: impl Fn(i64) -> i32,
    ) -> (Vec<Day>, bool) {
        let mut visits = self
            .timeline
            .matching(&self.visits, filter, domain, range.start);
        let mut days = group_days(visits.by_ref().take(range.len()), now, &offset_at);
        let more = visits.next().is_some();
        if filter.is_empty() && domain.is_none() {
            self.count_boundary_days(&mut days, range.start > 0, more, offset_at);
        }
        (days, more)
    }

    fn count_boundary_days(
        &self,
        days: &mut [Day],
        has_previous: bool,
        has_next: bool,
        offset_at: impl Fn(i64) -> i32,
    ) {
        if has_previous && let Some(first) = days.first_mut() {
            first.total_visits = Some(self.count_day_visits(first.date_key, &offset_at));
        }
        if has_next
            && let Some(last) = days.last_mut()
            && last.total_visits.is_none()
        {
            last.total_visits = Some(self.count_day_visits(last.date_key, offset_at));
        }
    }

    fn count_day_visits(&self, day: i64, offset_at: impl Fn(i64) -> i32) -> usize {
        // A local day can overlap the preceding or following UTC day. Check
        // the offset per visit so that a clock change does not skew the total.
        let start = i128::from(day - 1) * i128::from(MS_PER_DAY);
        let end = i128::from(day + 2) * i128::from(MS_PER_DAY);
        self.timeline
            .between(&self.visits, start..end)
            .filter(|visit| local_day(visit.timestamp_ms, offset_at(visit.timestamp_ms)) == day)
            .count()
    }

    pub fn delete_visits(&mut self, visits: &[Visit]) -> Result<(), String> {
        let keys: HashSet<_> = visits.iter().map(|visit| visit.id).collect();
        self.rewrite_without(&keys)
    }

    pub fn plan_site_deletion(&self, visits: &[Visit]) -> Option<SiteDeletion> {
        let prefixes = compact_site_prefixes(
            visits
                .iter()
                .filter_map(|visit| site_prefix(&visit.url))
                .collect(),
        );
        (!prefixes.is_empty()).then_some(SiteDeletion {
            prefixes,
            candidate_ids: HashSet::new(),
            next: 0,
            end: self.next_id,
        })
    }

    fn has_deleted_visit(&self, deleted: &HashSet<usize>) -> bool {
        // Visit IDs increase in storage order, even when timestamps are out of order.
        const SMALL_SELECTION: usize = 32;
        if deleted.len() <= SMALL_SELECTION {
            return deleted.iter().any(|id| {
                self.visits
                    .binary_search_by_key(id, |visit| visit.id)
                    .is_ok()
            });
        }
        self.visits.iter().any(|visit| deleted.contains(&visit.id))
    }

    fn rewrite_without(&mut self, deleted: &HashSet<usize>) -> Result<(), String> {
        if !self.has_deleted_visit(deleted) {
            return Ok(());
        }
        let kept = self
            .visits
            .iter()
            .filter(|visit| !deleted.contains(&visit.id));
        write_history_snapshot(&self.path, kept)?;
        self.visits.retain(|visit| !deleted.contains(&visit.id));
        self.rebuild_indexes();
        Ok(())
    }
}

pub struct SiteDeletion {
    prefixes: Vec<String>,
    candidate_ids: HashSet<usize>,
    next: usize,
    end: usize,
}

impl SiteDeletion {
    /// Scan at most one batch. Do not change history until the scan commits.
    pub fn scan_batch(&mut self, history: &History, batch_size: usize) -> bool {
        let start = history.visits.partition_point(|visit| visit.id < self.next);
        let remaining = &history.visits[start..];
        let (batch, rest) = remaining.split_at(batch_size.min(remaining.len()));
        for visit in batch {
            if visit.id >= self.end {
                return true;
            }
            self.next = visit.id + 1;
            if matches_site_prefix(&self.prefixes, &visit.url) {
                self.candidate_ids.insert(visit.id);
            }
        }
        rest.first().is_none_or(|visit| visit.id >= self.end)
    }

    pub fn commit(self, history: &mut History) -> Result<(), String> {
        history.rewrite_without(&self.candidate_ids)
    }
}

fn compact_site_prefixes(mut prefixes: Vec<&str>) -> Vec<String> {
    prefixes.sort_unstable();
    // A shorter prefix sorts immediately before the range it covers.
    prefixes.dedup_by(|candidate, retained| candidate.starts_with(*retained));
    prefixes.into_iter().map(str::to_owned).collect()
}

fn matches_site_prefix(prefixes: &[String], url: &str) -> bool {
    // A linear scan is cheaper for small selections.
    if prefixes.len() <= 16 {
        return prefixes.iter().any(|prefix| url.starts_with(prefix));
    }
    // No stored prefix covers another, so only the preceding prefix can match.
    let end = prefixes.partition_point(|prefix| prefix.as_str() <= url);
    end.checked_sub(1)
        .is_some_and(|index| url.starts_with(&prefixes[index]))
}

fn site_prefix(url: &str) -> Option<&str> {
    static SITE_URL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^([0-9A-Za-z-]{1,63}://[0-9A-Za-z-]{1,63}(?:\.[0-9A-Za-z-]{1,63})+)(?:/|$)")
            .expect("valid site URL prefix pattern")
    });
    Some(SITE_URL.captures(url)?.get(1)?.as_str())
}

pub fn visit_host(url: &str) -> Option<String> {
    url::Url::parse(url).ok()?.host_str().map(str::to_owned)
}

fn group_days<'a>(
    visits: impl Iterator<Item = &'a Visit>,
    now: SystemTime,
    offset_at: impl Fn(i64) -> i32,
) -> Vec<Day> {
    let now_ms = signed_timestamp_ms(now);
    let now_day = local_day(now_ms, offset_at(now_ms));
    let mut days: Vec<Day> = Vec::new();
    for visit in visits {
        let day = local_day(visit.timestamp_ms, offset_at(visit.timestamp_ms));
        if days.last().is_none_or(|group| group.date_key != day) {
            days.push(Day {
                date_key: day,
                label: day_label(day, now_day),
                visits: Vec::new(),
                total_visits: None,
            });
        }
        days.last_mut()
            .expect("group exists")
            .visits
            .push(visit.clone());
    }
    days
}

fn write_history_snapshot<'a>(
    path: &Path,
    visits: impl IntoIterator<Item = &'a Visit>,
) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let error =
        |error: &dyn std::fmt::Display| format!("rewrite history {}: {error}", path.display());
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|err| error(&err))?;
    write_visit_lines(temp.as_file_mut(), visits).map_err(|err| error(&err))?;
    temp.as_file().sync_all().map_err(|err| error(&err))?;
    temp.persist(path).map_err(|err| error(&err))?;
    Ok(())
}

fn write_visit_lines<'a>(
    file: &mut std::fs::File,
    visits: impl IntoIterator<Item = &'a Visit>,
) -> std::io::Result<()> {
    let mut writer = BufWriter::new(file);
    for visit in visits {
        serde_json::to_writer(&mut writer, visit)?;
        writer.write_all(b"\n")?;
    }
    writer.flush()
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    #[test]
    fn filtered_pages_do_not_report_unfiltered_local_day_totals() {
        use std::time::{Duration, UNIX_EPOCH};

        let directory = tempfile::tempdir().unwrap();
        let mut history = History::open(directory.path().join("history.jsonl")).unwrap();
        for (timestamp, url, title) in [
            (86_399_000, "https://notes.test/old", "CAFÉ Old"),
            (86_400_000, "https://notes.test/plain", "Plain note"),
            (86_401_000, "https://other.test/cafe", "CAFÉ Other"),
            (86_402_000, "https://notes.test/new", "CAFÉ New"),
            (86_403_000, "https://other.test/plain", "Plain article"),
        ] {
            let at = UNIX_EPOCH + Duration::from_millis(timestamp);
            history.record_visit(url, title, at).unwrap();
        }
        let now = UNIX_EPOCH + Duration::from_millis(86_404_000);
        let page = |filter, domain| history.page(filter, domain, 1..2, now, |_| 3600);

        for (filter, domain, title, total) in [
            ("", None, "CAFÉ New", Some(5)),
            ("café", None, "CAFÉ Other", None),
            ("", Some("notes.test"), "Plain note", None),
        ] {
            let (days, more) = page(filter, domain);
            assert!(more);
            assert_eq!(days.len(), 1);
            assert_eq!(days[0].date_key, 1);
            assert_eq!(days[0].total_visits, total);
            assert_eq!(days[0].visits.len(), 1);
            assert_eq!(days[0].visits[0].title, title);
        }
    }

    #[test]
    fn many_site_prefixes_match_like_a_linear_scan() {
        let urls: Vec<_> = (0..20)
            .map(|site| format!("https://s{site:02}.test/page"))
            .chain(["https://s03.test/other".into()])
            .collect();
        let prefixes =
            compact_site_prefixes(urls.iter().filter_map(|url| site_prefix(url)).collect());
        assert_eq!(prefixes.len(), 20);
        for url in [
            "https://s00.test",
            "https://s07.test/a",
            "https://s19.test",
            "https://s07.testing.org/",
            "https://s20.test/",
            "https://a.test/",
            "https://s1.test/",
            "http://s07.test/",
        ] {
            let linear = prefixes
                .iter()
                .any(|prefix| url.starts_with(prefix.as_str()));
            assert_eq!(matches_site_prefix(&prefixes, url), linear, "{url}");
        }
        assert!(matches_site_prefix(&prefixes, "https://s19.test"));
        assert!(!matches_site_prefix(&prefixes, "https://s20.test/"));
    }

    #[test]
    fn site_prefixes_follow_sidebery_dotted_host_and_path_boundary_rules() {
        assert_eq!(
            site_prefix("https://notes.test/a"),
            Some("https://notes.test")
        );
        assert_eq!(
            site_prefix("https://notes.test"),
            Some("https://notes.test")
        );
        for url in [
            "http://localhost/admin",
            "https://notes.test:8080/a",
            "https://notes.test?q=1",
            "about:blank",
        ] {
            assert_eq!(site_prefix(url), None, "{url}");
        }
    }

    #[test]
    fn reports_write_failure_even_for_a_single_buffered_visit() {
        let visit = Visit {
            id: 0,
            timestamp_ms: 1,
            t_us: None,
            url: "https://example.test/".into(),
            title: "First".into(),
        };
        let mut full = std::fs::File::options()
            .write(true)
            .open("/dev/full")
            .unwrap();
        let error = write_visit_lines(&mut full, &[visit]).unwrap_err();
        assert_eq!(error.raw_os_error(), Some(libc::ENOSPC));
    }
}
