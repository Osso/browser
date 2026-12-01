//! Remove one site's cookies from the tab's current WebKit session.

use wpe_webkit::{
    NetworkSession, WebViewExt as _, WebsiteDataManagerExtManual as _, WebsiteDataTypes,
};

use super::{EngineState, TabId, report_failure};

impl EngineState {
    pub(super) fn clear_site_cookies(&self, tab: TabId) {
        let Some((url, session)) = self.cookie_site(tab) else {
            return;
        };
        let Some(host) = cookie_host(&url) else {
            return;
        };
        let Some(manager) = session.website_data_manager() else {
            return;
        };
        let events = self.events.clone();
        glib::MainContext::ref_thread_default().spawn_local(async move {
            let cookies = WebsiteDataTypes::COOKIES;
            let records = match manager.fetch_future(cookies).await {
                Ok(records) => records,
                Err(error) => {
                    return report_failure(&events, format!("read cookies for {host}: {error}"));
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
                    Ok(()) => log::info!("Cleared cookies for {host} in tab {tab}'s session"),
                    Err(error) => {
                        report_failure(&events, format!("clear cookies for {host}: {error}"))
                    }
                },
            );
        });
    }

    fn cookie_site(&self, tab: TabId) -> Option<(String, NetworkSession)> {
        if let Some(active) = self.tabs.get(&tab) {
            let view = &active.web_view;
            return Some((view.uri()?.to_string(), view.network_session()?));
        }
        let (url, container) = self.unloaded.get(&tab)?.site()?;
        Some((
            url.to_owned(),
            self.sessions.find(container)?.network.clone(),
        ))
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
