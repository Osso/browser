//! Keeps chronological and search keys outside the JSONL persistence model.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::{Visit, visit_host};

#[derive(Default)]
pub(super) struct Timeline {
    ordered: Vec<usize>,
    terms: Vec<SearchTerms>,
    hosts: HashSet<Rc<str>>,
}

struct SearchTerms {
    title: Option<String>,
    url: Option<String>,
    host: Option<Rc<str>>,
}

impl Timeline {
    pub(super) fn new(visits: &[Visit], distinct_urls: usize) -> Self {
        let mut ordered: Vec<_> = (0..visits.len()).collect();
        // Visit IDs are unique and break timestamp ties, so stability is unnecessary.
        ordered.sort_unstable_by_key(|&index| time_key(&visits[index]));
        let mut hosts = HashSet::new();
        // Reuse parsed hosts when visits substantially outnumber distinct URLs.
        let mut parsed =
            (distinct_urls < visits.len() / 2).then(|| HashMap::with_capacity(distinct_urls));
        let terms = visits
            .iter()
            .map(|visit| {
                let host = match &mut parsed {
                    Some(cache) => cache
                        .entry(visit.url.as_str())
                        .or_insert_with(|| parse_host(&visit.url, &mut hosts))
                        .clone(),
                    None => parse_host(&visit.url, &mut hosts),
                };
                SearchTerms::new(visit, host)
            })
            .collect();
        Self {
            ordered,
            terms,
            hosts,
        }
    }

    /// Insert after equal or older timestamps; most live visits append here.
    pub(super) fn insert_last(&mut self, visits: &[Visit]) {
        let index = visits.len() - 1;
        let visit = &visits[index];
        let key = time_key(visit);
        let at = self
            .ordered
            .partition_point(|&other| time_key(&visits[other]) <= key);
        self.ordered.insert(at, index);
        let host = parse_host(&visit.url, &mut self.hosts);
        self.terms.push(SearchTerms::new(visit, host));
    }

    pub(super) fn update_title(&mut self, index: usize, title: &str) {
        self.terms[index].title = lowercase_search_key(title);
    }

    pub(super) fn between<'a>(
        &self,
        visits: &'a [Visit],
        range: std::ops::Range<i128>,
    ) -> impl Iterator<Item = &'a Visit> {
        let split = |timestamp_ms: i128| {
            let timestamp_us = timestamp_ms * 1000;
            self.ordered
                .partition_point(|&index| time_key(&visits[index]).0 < timestamp_us)
        };
        self.ordered[split(range.start)..split(range.end)]
            .iter()
            .map(|&index| &visits[index])
    }

    pub(super) fn matching<'a>(
        &'a self,
        visits: &'a [Visit],
        filter: &str,
        domain: Option<&'a str>,
        offset: usize,
    ) -> impl Iterator<Item = &'a Visit> + 'a {
        let host = domain.filter(|domain| self.hosts.contains(*domain));
        let needle = if domain.is_none() {
            filter.to_lowercase()
        } else {
            String::new()
        };
        let unfiltered = needle.is_empty() && domain.is_none();
        let (end, skip_matches) = if domain.is_some() && host.is_none() {
            (0, 0)
        } else if unfiltered {
            (self.ordered.len().saturating_sub(offset), 0)
        } else {
            (self.ordered.len(), offset)
        };
        self.ordered[..end]
            .iter()
            .rev()
            .filter(move |&&index| self.terms[index].matches(&visits[index], &needle, host))
            .skip(skip_matches)
            .map(|&index| &visits[index])
    }
}

impl SearchTerms {
    fn new(visit: &Visit, host: Option<Rc<str>>) -> Self {
        Self {
            title: lowercase_search_key(&visit.title),
            url: lowercase_search_key(&visit.url),
            host,
        }
    }
}

fn parse_host(url: &str, hosts: &mut HashSet<Rc<str>>) -> Option<Rc<str>> {
    visit_host(url).map(|host| intern_host(hosts, &host))
}

fn intern_host(hosts: &mut HashSet<Rc<str>>, host: &str) -> Rc<str> {
    if let Some(existing) = hosts.get(host) {
        return existing.clone();
    }
    let host: Rc<str> = Rc::from(host);
    hosts.insert(host.clone());
    host
}

// Lowercase ASCII text already has the representation needed for search.
fn lowercase_search_key(text: &str) -> Option<String> {
    if text
        .bytes()
        .all(|byte| byte.is_ascii() && !byte.is_ascii_uppercase())
    {
        None
    } else {
        Some(text.to_lowercase())
    }
}

impl SearchTerms {
    fn matches(&self, visit: &Visit, needle: &str, host: Option<&str>) -> bool {
        if let Some(host) = host {
            return self.host.as_deref() == Some(host);
        }
        needle.is_empty()
            || self
                .title
                .as_deref()
                .unwrap_or(&visit.title)
                .contains(needle)
            || self.url.as_deref().unwrap_or(&visit.url).contains(needle)
    }
}

fn time_key(visit: &Visit) -> (i128, Reverse<usize>) {
    let timestamp = visit
        .t_us
        .map_or_else(|| i128::from(visit.timestamp_ms) * 1000, i128::from);
    (timestamp, Reverse(visit.id))
}
