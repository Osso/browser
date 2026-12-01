//! Queries and deletes visits selected in the history panel.

use std::collections::HashSet;
use std::io::Write;
use std::ops::Range;
use std::path::Path;
use std::time::SystemTime;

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
            .matching(&self.visits, filter, domain)
            .skip(range.start);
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
        let start = (day - 1) * MS_PER_DAY;
        let end = (day + 2) * MS_PER_DAY;
        self.timeline
            .between(&self.visits, start..end)
            .filter(|visit| local_day(visit.timestamp_ms, offset_at(visit.timestamp_ms)) == day)
            .count()
    }

    pub fn delete_visits(&mut self, visits: &[Visit]) -> Result<(), String> {
        let keys: HashSet<_> = visits.iter().map(|visit| visit.id).collect();
        self.rewrite_without(|visit| keys.contains(&visit.id))
    }

    pub fn delete_sites(&mut self, visits: &[Visit]) -> Result<(), String> {
        let hosts: HashSet<_> = visits
            .iter()
            .filter_map(|visit| visit_host(&visit.url))
            .collect();
        self.rewrite_without(|visit| {
            visit_host(&visit.url).is_some_and(|host| hosts.contains(&host))
        })
    }

    fn rewrite_without(&mut self, delete: impl Fn(&Visit) -> bool) -> Result<(), String> {
        let kept: Vec<_> = self
            .visits
            .iter()
            .filter(|visit| !delete(visit))
            .cloned()
            .collect();
        if kept.len() != self.visits.len() {
            write_history_snapshot(&self.path, &kept)?;
            self.replace_visits(kept);
        }
        Ok(())
    }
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

fn write_history_snapshot(path: &Path, visits: &[Visit]) -> Result<(), String> {
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let error =
        |error: &dyn std::fmt::Display| format!("rewrite history {}: {error}", path.display());
    let mut temp = tempfile::NamedTempFile::new_in(parent).map_err(|err| error(&err))?;
    for visit in visits {
        serde_json::to_writer(&mut temp, visit).map_err(|err| error(&err))?;
        temp.write_all(b"\n").map_err(|err| error(&err))?;
    }
    temp.as_file().sync_all().map_err(|err| error(&err))?;
    temp.persist(path).map_err(|err| error(&err))?;
    Ok(())
}
