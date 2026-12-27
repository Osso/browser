//! Website favicons for lists of visited pages.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use gpui_kit::Image;

use crate::history::visit_host;

/// Pages of one host can have different icons, such as documents and sheets on
/// `docs.google.com`. A page without a known icon gets the latest icon of its host.
#[derive(Default)]
pub(super) struct SiteIcons {
    by_page: HashMap<String, Arc<Image>>,
    by_host: HashMap<String, Arc<Image>>,
    queried: HashSet<String>,
}

impl SiteIcons {
    pub(super) fn get(&self, url: &str) -> Option<&Arc<Image>> {
        self.by_page
            .get(url)
            .or_else(|| self.by_host.get(&visit_host(url)?))
    }

    pub(super) fn remember(&mut self, url: &str, image: Arc<Image>) {
        if let Some(host) = visit_host(url) {
            self.by_page.insert(url.to_owned(), image.clone());
            self.by_host.insert(host, image);
        }
    }

    /// The pages to look up in WebKit's favicon databases: those without an
    /// icon of their own, each page only once.
    pub(super) fn take_missing<'a>(
        &mut self,
        urls: impl Iterator<Item = &'a String>,
    ) -> Vec<String> {
        urls.filter(|url| {
            let needs_icon = visit_host(url).is_some() && !self.by_page.contains_key(*url);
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
    fn missing_icons_keep_url_order_and_skip_known_pages_and_queried_urls() {
        let known = "https://cached.test/page".to_owned();
        let first = "https://notes.test/a".to_owned();
        let second = "https://notes.test/b".to_owned();
        let invalid = "invalid URL".to_owned();
        let mut icons = SiteIcons::default();
        let image = Arc::new(Image::from_bytes(ImageFormat::Png, Vec::new()));
        icons.remember(&known, image);
        assert!(icons.get(&first).is_none());
        let rows = [&known, &first, &invalid, &first, &second];
        assert_eq!(
            icons.take_missing(rows.into_iter()),
            [first.clone(), second.clone()]
        );
        assert!(icons.take_missing(rows.into_iter()).is_empty());
    }

    #[test]
    fn a_page_shows_its_own_icon_before_the_icon_of_its_host() {
        let image = |byte| Arc::new(Image::from_bytes(ImageFormat::Png, vec![byte]));
        let mut icons = SiteIcons::default();
        icons.remember("https://docs.test/document", image(1));
        icons.remember("https://docs.test/sheet", image(2));
        let shown = |page: &str| icons.get(page).map(|icon| icon.bytes.clone());
        assert_eq!(shown("https://docs.test/document"), Some(vec![1]));
        assert_eq!(shown("https://docs.test/sheet"), Some(vec![2]));
        assert_eq!(shown("https://docs.test/other"), Some(vec![2]));
        assert_eq!(shown("https://else.test/document"), None);
    }
}
