//! Remove one site's cookies from the tab's current WebKit session.

use wpe_webkit::{
    NetworkSession, WebViewExt as _, WebsiteDataManagerExtManual as _, WebsiteDataTypes,
};

use super::{EngineState, TabId, report_failure};

impl EngineState {
    pub(super) fn clear_site_cookies(&self, tab: TabId) {
        let Some((url, session, private)) = self.cookie_site(tab) else {
            return;
        };
        let Some(host) = cookie_host(&url) else {
            return;
        };
        let Some(manager) = session.website_data_manager() else {
            return;
        };
        let scope = if private {
            format!("private tab {tab}")
        } else {
            host.clone()
        };
        let events = self.events.clone();
        glib::MainContext::ref_thread_default().spawn_local(async move {
            let cookies = WebsiteDataTypes::COOKIES;
            let records = match manager.fetch_future(cookies).await {
                Ok(records) => records,
                Err(error) => {
                    return report_failure(&events, format!("read cookies for {scope}: {error}"));
                }
            };
            let site: Vec<_> = records
                .iter()
                .filter(|record| {
                    record
                        .name()
                        .is_some_and(|name| name.eq_ignore_ascii_case(&host))
                })
                .collect();
            if site.is_empty() {
                return;
            }
            manager.remove(
                cookies,
                &site,
                gio::Cancellable::NONE,
                move |result| match result {
                    Ok(()) => log::info!("Cleared cookies for {scope} in tab {tab}'s session"),
                    Err(error) => {
                        report_failure(&events, format!("clear cookies for {scope}: {error}"))
                    }
                },
            );
        });
    }

    fn cookie_site(&self, tab: TabId) -> Option<(String, NetworkSession, bool)> {
        if let Some(active) = self.tabs.get(&tab) {
            let view = &active.web_view;
            let private = active
                .window
                .is_some_and(|id| self.sessions.private(id).is_some());
            return Some((view.uri()?.to_string(), view.network_session()?, private));
        }
        let saved = self.unloaded.get(&tab)?;
        let (url, container) = saved.site()?;
        let session = self.sessions.find_for_window(saved.window, container)?;
        let private = self.sessions.private(saved.window).is_some();
        Some((url.to_owned(), session.network.clone(), private))
    }
}

fn cookie_host(url: &str) -> Option<String> {
    let url = url::Url::parse(url).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    url.host_str().map(str::to_owned)
}

#[cfg(test)]
mod tests {
    use super::cookie_host;

    #[test]
    fn cookie_site_uses_the_exact_http_host_not_the_url_or_parent_domain() {
        assert_eq!(
            cookie_host("https://shop.example.test:8080/log-in?next=/"),
            Some("shop.example.test".into())
        );
        assert_eq!(cookie_host("file:///tmp/page.html"), None);
        assert_eq!(cookie_host("about:config"), None);
    }
}
