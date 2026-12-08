//! Keeps chronological and search keys outside the JSONL persistence model.

use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use super::Visit;

#[derive(Default)]
pub(super) struct Timeline {
    ordered: Vec<usize>,
    terms: Vec<SearchTerms>,
    hosts: HashSet<Rc<str>>,
}

struct SearchTerms {
    title: Option<String>,
    url: UrlSearchTerms,
}

#[derive(Clone)]
struct UrlSearchTerms {
    lowercase: Option<Rc<str>>,
    host: Option<Rc<str>>,
}

impl Timeline {
    pub(super) fn new(visits: &[Visit], distinct_urls: usize) -> Self {
        let mut ordered: Vec<_> = (0..visits.len()).collect();
        // Visit IDs are unique and break timestamp ties, so stability is unnecessary.
        ordered.sort_unstable_by_key(|&index| time_key(&visits[index]));
        let mut hosts = HashSet::new();
        // Reuse URL search terms when visits substantially outnumber distinct URLs.
        let mut parsed =
            (distinct_urls < visits.len() / 2).then(|| HashMap::with_capacity(distinct_urls));
        let terms = visits
            .iter()
            .map(|visit| {
                let url = match &mut parsed {
                    Some(cache) => cache
                        .entry(visit.url.as_str())
                        .or_insert_with(|| UrlSearchTerms::new(&visit.url, &mut hosts))
                        .clone(),
                    None => UrlSearchTerms::new(&visit.url, &mut hosts),
                };
                SearchTerms::new(visit, url)
            })
            .collect();
        Self {
            ordered,
            terms,
            hosts,
        }
    }

    /// Insert after equal or older timestamps; most live visits append here.
    pub(super) fn insert_last(&mut self, visits: &[Visit], previous_same_url: Option<usize>) {
        let index = visits.len() - 1;
        let visit = &visits[index];
        let key = time_key(visit);
        let at_end = self
            .ordered
            .last()
            .is_none_or(|&last| time_key(&visits[last]) <= key);
        let at = if at_end {
            self.ordered.len()
        } else {
            self.ordered
                .partition_point(|&other| time_key(&visits[other]) <= key)
        };
        self.ordered.insert(at, index);
        let url = match previous_same_url {
            Some(previous) => self.terms[previous].url.clone(),
            None => UrlSearchTerms::new(&visit.url, &mut self.hosts),
        };
        self.terms.push(SearchTerms::new(visit, url));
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
            .filter(move |&&index| {
                unfiltered || self.terms[index].matches(&visits[index], &needle, host)
            })
            .skip(skip_matches)
            .map(|&index| &visits[index])
    }
}

impl SearchTerms {
    fn new(visit: &Visit, url: UrlSearchTerms) -> Self {
        Self {
            title: lowercase_search_key(&visit.title),
            url,
        }
    }
}

impl UrlSearchTerms {
    fn new(url: &str, hosts: &mut HashSet<Rc<str>>) -> Self {
        Self {
            lowercase: lowercase_url_key(url),
            host: parse_host(url, hosts),
        }
    }
}

fn lowercase_url_key(url: &str) -> Option<Rc<str>> {
    if !url.is_ascii() {
        return Some(Rc::from(url.to_lowercase()));
    }
    if !url.bytes().any(|byte| byte.is_ascii_uppercase()) {
        return None;
    }
    let mut key: Rc<str> = Rc::from(url);
    Rc::make_mut(&mut key).make_ascii_lowercase();
    Some(key)
}

fn parse_host(url: &str, hosts: &mut HashSet<Rc<str>>) -> Option<Rc<str>> {
    let url = url::Url::parse(url).ok()?;
    url.host_str().map(|host| intern_host(hosts, host))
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
            return self.url.host.as_deref() == Some(host);
        }
        self.title
            .as_deref()
            .unwrap_or(&visit.title)
            .contains(needle)
            || self
                .url
                .lowercase
                .as_deref()
                .unwrap_or(&visit.url)
                .contains(needle)
    }
}

fn time_key(visit: &Visit) -> (i128, Reverse<usize>) {
    let timestamp = visit
        .t_us
        .map_or_else(|| i128::from(visit.timestamp_ms) * 1000, i128::from);
    (timestamp, Reverse(visit.id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_keys_lowercase_any_uppercase_or_non_ascii_title() {
        assert_eq!(lowercase_search_key("plain notes"), None);
        assert_eq!(lowercase_search_key("NASA").as_deref(), Some("nasa"));
        assert_eq!(
            lowercase_search_key("Mixed Case").as_deref(),
            Some("mixed case")
        );
        assert_eq!(lowercase_search_key("ÉTÉ").as_deref(), Some("été"));
    }

    #[test]
    fn between_includes_lower_bound_ties_but_excludes_upper_bound_ties() {
        let visit = |id, timestamp_ms, t_us| Visit {
            id,
            timestamp_ms,
            t_us,
            url: format!("https://clock.test/{id}"),
            title: format!("Visit {id}"),
        };
        let mut visits = vec![
            visit(0, 0, Some(0)),
            visit(1, -1, Some(-1)),
            visit(2, -2, Some(-1_001)),
            visit(3, -1, Some(-1_000)),
            visit(4, 0, None),
        ];
        let mut timeline = Timeline::new(&visits, visits.len());
        visits.push(visit(5, -1, None));
        timeline.insert_last(&visits, None);

        let ids: Vec<_> = timeline
            .between(&visits, -1..0)
            .map(|visit| visit.id)
            .collect();
        assert_eq!(ids, [5, 3, 1]);
    }
}
