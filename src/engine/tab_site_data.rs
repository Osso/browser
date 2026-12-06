//! Remove one site's cookies from the tab's current WebKit session.

use std::ffi::{CStr, CString};
use std::ptr;

use wpe_webkit::{
    NetworkSession, WebViewExt as _, WebsiteDataManagerExtManual as _, WebsiteDataTypes,
};

use super::{EngineState, TabId, report_failure};

impl EngineState {
    pub(super) fn clear_site_cookies(&self, tab: TabId) {
        let Some((url, session, private)) = self.cookie_site(tab) else {
            return;
        };
        let Some(domain) = cookie_domain(&url) else {
            return;
        };
        let Some(manager) = session.website_data_manager() else {
            return;
        };
        let scope = if private {
            format!("private tab {tab}")
        } else {
            domain.clone()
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
                        .is_some_and(|name| matches_cookie_domain(&name, &domain))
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

fn cookie_domain(url: &str) -> Option<String> {
    let url = url::Url::parse(url).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?.trim_end_matches('.');
    let hostname = CString::new(host).ok()?;
    // libsoup returns a pointer into the hostname. Keep its storage alive until we copy it.
    let base = unsafe { soup::ffi::soup_tld_get_base_domain(hostname.as_ptr(), ptr::null_mut()) };
    if base.is_null() {
        return Some(host.to_owned());
    }
    let domain = unsafe { CStr::from_ptr(base) };
    Some(
        domain
            .to_str()
            .expect("URL hostname must be ASCII")
            .to_owned(),
    )
}

fn matches_cookie_domain(name: &str, domain: &str) -> bool {
    let name = name.trim_matches('.').to_ascii_lowercase();
    name == domain
        || name
            .strip_suffix(domain)
            .is_some_and(|prefix| prefix.ends_with('.'))
}

#[cfg(test)]
mod tests {
    use super::{cookie_domain, matches_cookie_domain};

    #[test]
    fn cookie_site_matches_sibling_hosts_under_the_registrable_domain() {
        let domain = cookie_domain("https://shop.example.co.uk:8080/log-in?next=/").unwrap();
        assert_eq!(domain, "example.co.uk");
        assert!(matches_cookie_domain(".example.co.uk", &domain));
        assert!(matches_cookie_domain("account.example.co.uk", &domain));
        assert!(matches_cookie_domain("Account.EXAMPLE.co.uk", &domain));
        assert_eq!(
            cookie_domain("https://shop.example.co.uk./"),
            Some(domain.clone())
        );
        assert!(!matches_cookie_domain("other-example.co.uk", &domain));
        assert!(!matches_cookie_domain("co.uk", &domain));
        assert_eq!(
            cookie_domain("http://127.0.0.1:9000"),
            Some("127.0.0.1".into())
        );
        assert_eq!(cookie_domain("file:///tmp/page.html"), None);
        assert_eq!(cookie_domain("about:config"), None);
    }
}
