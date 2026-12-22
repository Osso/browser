//! Each navigation owns its own failure list. Resources retain only a weak
//! reference, so late callbacks cannot add entries to a newer document.
use serde::Serialize;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use url::Url;
use wpe_webkit::{LoadEvent, NetworkError, WebResource, WebView, WebViewExt as _};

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

#[derive(Default, Clone)]
pub(super) struct FailedRequests(Rc<RefCell<Document>>);

impl FailedRequests {
    pub(super) fn connect(view: &WebView) -> Self {
        let current = Self::default();
        let navigation = current.clone();
        view.connect_load_changed(move |_, event| {
            if event == LoadEvent::Started {
                navigation.0.replace(Default::default());
            }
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

    fn track(&self, resource: &WebResource, method: String) {
        let document = Rc::downgrade(&self.0.borrow());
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
        serde_json::to_string(&*self.0.borrow().borrow())
            .expect("failure records contain only strings and numbers")
    }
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
