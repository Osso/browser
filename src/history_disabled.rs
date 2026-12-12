//! Address-bar row data when there is no persistent history provider.

pub struct Visit {
    pub url: String,
    pub title: String,
}

#[derive(Default)]
pub struct Suggestions {
    pub autofill: Option<String>,
    pub visits: Vec<Visit>,
}

pub fn visit_host(url: &str) -> Option<String> {
    url::Url::parse(url).ok()?.host_str().map(str::to_owned)
}
