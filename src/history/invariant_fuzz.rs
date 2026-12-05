//! Random operations checked against the live and reopened history views.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use super::{Day, History, MS_PER_DAY, Suggestions, Visit};

const SEEDS: u64 = 512;
const STEPS: usize = 40;
const REOPEN_INTERVAL: usize = 5;
const OFFSET_SECONDS: i32 = 3600;
const URLS: &[&str] = &[
    "https://notes.test/",
    "https://notes.test/archive",
    "http://notes.test/archive",
    "https://other.test/notes.test",
    "https://other.test/Caf%C3%A9",
];
const TITLES: &[&str] = &["", "Café", "STRASSE", "straße", "Notes", "CAFÉ notes"];
const FILTERS: &[&str] = &["", "CAFÉ", "straße", "strasse", "notes", "missing"];
const TIMESTAMPS: &[i64] = &[
    -1000,
    0,
    1000,
    2000,
    31_000,
    MS_PER_DAY - 3_600_001,
    MS_PER_DAY - 3_600_000,
    MS_PER_DAY + 1000,
    5 * MS_PER_DAY,
];

/// Xorshift64; the seed determines the entire replay.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick<T: Copy>(&mut self, values: &[T]) -> T {
        values[self.below(values.len())]
    }

    fn selection(&mut self, visits: &[Visit]) -> Vec<Visit> {
        visits
            .iter()
            .filter(|_| self.below(3) == 0)
            .cloned()
            .collect()
    }
}

fn at(ms: i64) -> SystemTime {
    let duration = Duration::from_millis(ms.unsigned_abs());
    if ms < 0 {
        UNIX_EPOCH - duration
    } else {
        UNIX_EPOCH + duration
    }
}

fn now() -> SystemTime {
    at(10 * MS_PER_DAY)
}

fn offset(_: i64) -> i32 {
    OFFSET_SECONDS
}

fn visits(days: &[Day]) -> impl Iterator<Item = &Visit> {
    days.iter().flat_map(|day| &day.visits)
}

fn all_visits(history: &History) -> Vec<Visit> {
    history
        .days("", now(), offset)
        .into_iter()
        .flat_map(|day| day.visits)
        .collect()
}

#[derive(Debug)]
enum Operation {
    Record(&'static str, &'static str, i64),
    Title(&'static str, &'static str, bool),
    Delete(Vec<Visit>),
    DeleteSites(Vec<Visit>),
    Clear,
    Query(&'static str, Range<usize>),
}

impl Operation {
    fn generate(rng: &mut Rng, history: &History) -> Self {
        match rng.below(16) {
            0..=8 => Self::Record(rng.pick(URLS), rng.pick(TITLES), rng.pick(TIMESTAMPS)),
            9..=10 => Self::Title(rng.pick(URLS), rng.pick(TITLES), rng.below(4) == 0),
            11 => Self::Delete(rng.selection(&all_visits(history))),
            12 => Self::DeleteSites(rng.selection(&all_visits(history))),
            13 => Self::Clear,
            _ => {
                let start = rng.below(5);
                Self::Query(rng.pick(FILTERS), start..start + 1 + rng.below(4))
            }
        }
    }

    fn apply(&self, history: &mut History) {
        match self {
            Self::Record(url, title, ms) => record(history, url, title, *ms),
            Self::Title(url, title, loading) => history.update_title(url, title, *loading).unwrap(),
            Self::Delete(selected) => delete(history, selected, false),
            Self::DeleteSites(selected) => delete(history, selected, true),
            Self::Clear => {
                history.clear().unwrap();
                assert!(all_visits(history).is_empty());
            }
            Self::Query(filter, range) => {
                check_page(history, filter, range.clone());
                history.suggestions(filter, range.len(), now());
            }
        }
    }

    fn deletes(&self) -> bool {
        matches!(self, Self::Delete(_) | Self::DeleteSites(_) | Self::Clear)
    }
}

fn record(history: &mut History, url: &str, title: &str, ms: i64) {
    if ms < 0 {
        // Live recording rejects pre-epoch times; it must not mutate the store.
        let before = snapshot(history);
        assert!(history.record_visit(url, title, at(ms)).is_err());
        assert_eq!(snapshot(history), before);
    } else {
        history.record_visit(url, title, at(ms)).unwrap();
    }
}

fn site(url: &str) -> &str {
    // Every URL in the pool has a path and a simple scheme + hostname.
    let (_, rest) = url.split_once("://").unwrap();
    let path = rest.find('/').unwrap();
    &url[..url.len() - rest.len() + path]
}

fn delete(history: &mut History, selected: &[Visit], by_site: bool) {
    let mut expected = all_visits(history);
    if by_site {
        expected.retain(|visit| !selected.iter().any(|v| visit.url.starts_with(site(&v.url))));
        if let Some(mut deletion) = history.plan_site_deletion(selected) {
            while !deletion.scan_batch(history, 2) {}
            deletion.commit(history).unwrap();
        }
    } else {
        let ids: HashSet<_> = selected.iter().map(|visit| visit.id).collect();
        expected.retain(|visit| !ids.contains(&visit.id));
        history.delete_visits(selected).unwrap();
    }
    assert_eq!(
        all_visits(history),
        expected,
        "deletion changed the wrong visits"
    );
}

fn time_key(visit: &Visit) -> (i128, Reverse<usize>) {
    let micros = visit
        .t_us
        .map_or(i128::from(visit.timestamp_ms) * 1000, i128::from);
    (micros, Reverse(visit.id))
}

fn check_days(history: &History) {
    let days = history.days("", now(), offset);
    let mut ids = HashSet::new();
    let mut previous = None;
    for day in &days {
        assert!(!day.visits.is_empty());
        assert_eq!(
            day.total_visits, None,
            "complete day needs no boundary total"
        );
        for visit in &day.visits {
            assert!(ids.insert(visit.id), "duplicate visit ID {}", visit.id);
            assert_eq!(
                day.date_key,
                (visit.timestamp_ms + i64::from(OFFSET_SECONDS) * 1000).div_euclid(MS_PER_DAY)
            );
            let key = time_key(visit);
            assert!(
                previous.is_none_or(|prev| prev > key),
                "visits out of order"
            );
            previous = Some(key);
        }
    }
    assert!(
        days.windows(2)
            .all(|pair| pair[0].date_key > pair[1].date_key)
    );
}

fn check_page(history: &History, filter: &str, range: Range<usize>) {
    let full = history.days(filter, now(), offset);
    let expected: Vec<_> = visits(&full).skip(range.start).take(range.len()).collect();
    let (page, more) = history.page(filter, None, range.clone(), now(), offset);
    assert_eq!(
        visits(&page).collect::<Vec<_>>(),
        expected,
        "page differs from days"
    );
    assert_eq!(more, visits(&full).count() > range.end);
    for day in &page {
        let count = full
            .iter()
            .find(|all| all.date_key == day.date_key)
            .unwrap()
            .visits
            .len();
        if filter.is_empty() {
            assert_eq!(day.total_visits.unwrap_or(day.visits.len()), count);
        } else {
            assert_eq!(day.total_visits, None);
        }
    }
}

// IDs are session-local: reopen assigns dense IDs in the file's storage order.
// Compare relative ID order instead of requiring the same absolute ID after deletion.
fn visit_ranks(history: &History) -> HashMap<usize, usize> {
    let mut ids: Vec<_> = all_visits(history).iter().map(|visit| visit.id).collect();
    ids.sort_unstable();
    ids.into_iter()
        .enumerate()
        .map(|(rank, id)| (id, rank))
        .collect()
}

fn normalize_visits(visits: &mut [Visit], ranks: &HashMap<usize, usize>) {
    for visit in visits {
        visit.id = ranks[&visit.id];
    }
}

fn normalize_days(mut days: Vec<Day>, ranks: &HashMap<usize, usize>) -> Vec<Day> {
    for day in &mut days {
        normalize_visits(&mut day.visits, ranks);
    }
    days
}

#[derive(Debug, PartialEq, Eq)]
struct Snapshot {
    days: Vec<Day>,
    pages: Vec<(Vec<Day>, bool)>,
    suggestions: Vec<Suggestions>,
}

fn snapshot(history: &History) -> Snapshot {
    let ranks = visit_ranks(history);
    let days = normalize_days(history.days("", now(), offset), &ranks);
    let pages = [
        ("", None),
        ("CAFÉ", None),
        ("straße", None),
        ("", Some("notes.test")),
    ]
    .into_iter()
    .flat_map(|(filter, domain)| {
        [0..3, 1..5].map(|range| history.page(filter, domain, range, now(), offset))
    })
    .map(|(days, more)| (normalize_days(days, &ranks), more))
    .collect();
    let suggestions = FILTERS
        .iter()
        .map(|filter| {
            let mut results = history.suggestions(filter, 3, now());
            normalize_visits(&mut results.visits, &ranks);
            results
        })
        .collect();
    Snapshot {
        days,
        pages,
        suggestions,
    }
}

fn reopen(history: History, path: &Path) -> History {
    let before = snapshot(&history);
    drop(history);
    let reopened = History::open(path.to_owned()).unwrap();
    check_days(&reopened);
    assert_eq!(snapshot(&reopened), before, "history changed after reopen");
    reopened
}

fn run_seed(seed: u64, path: &Path, log: &mut Vec<String>) {
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut history = History::open(path.to_owned()).unwrap();
    for step in 1..=STEPS {
        let operation = Operation::generate(&mut rng, &history);
        log.push(format!("{step}: {operation:?}"));
        operation.apply(&mut history);
        check_days(&history);
        check_page(&history, "", 1..4);
        if step % REOPEN_INTERVAL == 0 || operation.deletes() {
            log.push("    reopen".into());
            history = reopen(history, path);
        }
    }
}

#[test]
fn random_operation_sequences_keep_history_invariants() {
    // Temporary files on tmpfs keep the fsync-heavy deletion operations fast.
    let dir = tempfile::tempdir_in("/dev/shm").unwrap();
    for seed in 1..=SEEDS {
        let path = dir.path().join(format!("{seed}.jsonl"));
        let mut log = Vec::new();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run_seed(seed, &path, &mut log);
        }));
        if let Err(panic) = result {
            eprintln!("seed {seed}:\n{}", log.join("\n"));
            std::panic::resume_unwind(panic);
        }
    }
}
