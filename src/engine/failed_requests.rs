//! Each navigation owns its own failure list. Resources retain only a weak
//! reference, so late callbacks cannot add entries to a newer document.
//! The error page of a failed load belongs to the navigation that failed.
use serde::Serialize;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use url::Url;
use wpe_webkit::{LoadEvent, NetworkError, PolicyError, WebResource, WebView, WebViewExt as _};

const MAX_FAILURES: usize = 256;

#[derive(Serialize)]
struct Failure {
    url: String,
    method: String,
    status: Option<u32>,
    error: Option<&'static str>,
}

pub(super) fn public_url(raw: &str) -> Option<String> {
    let mut url = Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    url.set_username("").ok()?;
    url.set_password(None).ok()?;
    url.set_query(None);
    url.set_fragment(None);
    Some(url.into())
}

type Document = Rc<RefCell<Vec<Failure>>>;

/// A page load that failed, and for which an error page is shown.
struct FailedPage {
    url: String,
    message: String,
    has_error_page: bool,
}

impl FailedPage {
    fn new(url: &str, message: &str) -> Self {
        FailedPage {
            url: url.into(),
            message: message.into(),
            has_error_page: false,
        }
    }

    /// WebKit loads the error page at the address that failed.
    fn starts_error_page(&mut self, view: &WebView) -> bool {
        let is_first = !std::mem::replace(&mut self.has_error_page, true);
        is_first && view.uri().as_deref() == Some(&self.url)
    }
}

#[derive(Default, Clone)]
pub(super) struct FailedRequests {
    document: Rc<RefCell<Document>>,
    page: Rc<RefCell<Option<FailedPage>>>,
}

impl FailedRequests {
    pub(super) fn connect(view: &WebView) -> Self {
        let current = Self::default();
        let navigation = current.clone();
        view.connect_load_changed(move |view, event| {
            if event == LoadEvent::Started {
                navigation.start(view);
            }
        });
        let page = current.page.clone();
        view.connect_load_failed(move |_, _, url, error| {
            if shows_error_page(error) {
                page.replace(Some(FailedPage::new(url, error.message())));
            }
            false
        });
        let page = current.page.clone();
        view.connect_load_failed_with_tls_errors(move |_, url, _, _| {
            page.replace(Some(FailedPage::new(url, "the certificate is not valid")));
            false
        });
        let requests = current.clone();
        view.connect_resource_load_started(move |_, resource, request| {
            let method = request
                .http_method()
                .map(|s| s.to_string())
                .unwrap_or_default();
            requests.track(resource, method);
        });
        current
    }

    fn start(&self, view: &WebView) {
        let mut page = self.page.borrow_mut();
        let is_error_page = page
            .as_mut()
            .is_some_and(|failed| failed.starts_error_page(view));
        if !is_error_page {
            *page = None;
            self.document.replace(Default::default());
        }
    }

    /// Why the page did not load, while the tab shows an error page instead.
    pub(super) fn page_error(&self) -> Option<String> {
        let page = self.page.borrow();
        let failed = page.as_ref().filter(|failed| failed.has_error_page)?;
        Some(format!("page did not load: {}", failed.message))
    }

    fn track(&self, resource: &WebResource, method: String) {
        let document = Rc::downgrade(&self.document.borrow());
        let error = Rc::new(Cell::new(None));
        let network = error.clone();
        resource.connect_failed(move |_, reason| {
            if network.get().is_none() && !reason.matches(NetworkError::Cancelled) {
                network.set(Some("network"));
            }
        });
        let tls = error.clone();
        resource.connect_failed_with_tls_errors(move |_, _, _| tls.set(Some("tls")));
        resource.connect_finished(move |resource| {
            let Some(document) = document.upgrade() else {
                return;
            };
            let status = resource
                .response()
                .map(|r| r.status_code())
                .filter(|s| *s > 0);
            if error.get().is_none() && status.is_none_or(|s| s < 400) {
                return;
            }
            let mut entries = document.borrow_mut();
            if entries.len() >= MAX_FAILURES {
                return;
            }
            if let Some(url) = resource.uri().as_deref().and_then(public_url) {
                entries.push(Failure {
                    url,
                    method: method.clone(),
                    status,
                    error: error.get(),
                });
            }
        });
    }

    pub(super) fn snapshot_json(&self) -> String {
        serde_json::to_string(&*self.document.borrow().borrow())
            .expect("failure records contain only strings and numbers")
    }
}

/// A stopped load and a load that became a download keep the old page.
fn shows_error_page(error: &glib::Error) -> bool {
    !error.matches(NetworkError::Cancelled)
        && !error.matches(PolicyError::FrameLoadInterruptedByPolicyChange)
}

#[test]
fn strips_private_url_parts_and_omits_non_web_schemes() {
    assert_eq!(
        public_url("https://name:private@example.org:8443/path?q=private#here").as_deref(),
        Some("https://example.org:8443/path")
    );
    assert_eq!(public_url("file:///private"), None);
    assert_eq!(public_url("data:text/plain,private"), None);
}
