//! Website favicons by host, for lists of visited pages.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::Image;

use crate::history::visit_host;

#[derive(Default)]
pub(super) struct SiteIcons {
    by_host: HashMap<String, Arc<Image>>,
    queried: HashSet<String>,
}

impl SiteIcons {
    pub(super) fn get(&self, url: &str) -> Option<&Arc<Image>> {
        self.by_host.get(&visit_host(url)?)
    }

    pub(super) fn remember(&mut self, url: &str, image: Arc<Image>) {
        if let Some(host) = visit_host(url) {
            self.by_host.insert(host, image);
        }
    }

    /// The pages to look up in WebKit's favicon databases: those whose host
    /// has no icon yet, each page only once.
    pub(super) fn take_missing<'a>(
        &mut self,
        urls: impl Iterator<Item = &'a String>,
    ) -> Vec<String> {
        urls.filter(|url| {
            if self.queried.contains(url.as_str()) {
                return false;
            }
            let needs_icon = visit_host(url).is_some_and(|host| !self.by_host.contains_key(&host));
            needs_icon && self.queried.insert((*url).clone())
        })
        .cloned()
        .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::ImageFormat;

    #[test]
    fn missing_icons_keep_url_order_and_skip_known_hosts_and_queried_urls() {
        let known = "https://cached.test/page".to_owned();
        let first = "https://notes.test/a".to_owned();
        let second = "https://notes.test/b".to_owned();
        let invalid = "invalid URL".to_owned();
        let mut icons = SiteIcons::default();
        let image = Arc::new(Image::from_bytes(ImageFormat::Png, Vec::new()));
        icons.remember("https://cached.test/other", image);
        assert!(icons.get(&known).is_some());
        assert!(icons.get(&first).is_none());
        let rows = [&known, &first, &invalid, &first, &second];
        assert_eq!(
            icons.take_missing(rows.into_iter()),
            [first.clone(), second.clone()]
        );
        assert!(icons.take_missing(rows.into_iter()).is_empty());
    }
}
