//! Remove one site's cookies from the tab's current WebKit session.

use std::ffi::{CStr, CString};
use std::ptr;

use gpui_kit::WindowId;
use wpe_webkit::{
    WebsiteData, WebsiteDataManager, WebsiteDataManagerExtManual as _, WebsiteDataTypes,
};

use super::{EngineState, report_failure};
use crate::containers::ContainerId;

impl EngineState {
    /// The page itself need not be open.
    pub(super) fn clear_site_cookies(
        &self,
        window: WindowId,
        container: Option<&ContainerId>,
        url: &str,
    ) {
        let Some(domain) = cookie_domain(url) else {
            return;
        };
        let session = self.sessions.find_for_window(window, container);
        let Some(manager) = session.and_then(|session| session.network.website_data_manager())
        else {
            let error = format!("clear cookies: no session for container {container:?}");
            return report_failure(&self.events, error);
        };
        let scope = if self.sessions.private(window).is_some() {
            "a private tab".to_owned()
        } else {
            domain.clone()
        };
        let events = self.events.clone();
        glib::MainContext::ref_thread_default().spawn_local(async move {
            match remove_cookies(&manager, &domain).await {
                Ok(()) => log::info!("Cleared cookies for {scope}"),
                Err(error) => {
                    report_failure(&events, format!("clear cookies for {scope}: {error}"))
                }
            }
        });
    }
}

async fn remove_cookies(manager: &WebsiteDataManager, domain: &str) -> Result<(), glib::Error> {
    let cookies = WebsiteDataTypes::COOKIES;
    let records = manager.fetch_future(cookies).await?;
    let is_of_site = |record: &&WebsiteData| {
        let name = record.name();
        name.is_some_and(|name| matches_cookie_domain(&name, domain))
    };
    let site: Vec<_> = records.iter().filter(is_of_site).collect();
    if site.is_empty() {
        return Ok(());
    }
    let (done, removed) = futures::channel::oneshot::channel();
    manager.remove(cookies, &site, gio::Cancellable::NONE, move |result| {
        let _ = done.send(result);
    });
    // WebKit always answers. A dropped answer means that Browser ends.
    removed.await.unwrap_or(Ok(()))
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
