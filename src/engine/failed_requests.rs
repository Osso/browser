//! Failed requests for the current document in one WebView.
//!
//! WPE reports transport failures on each `WebResource` and HTTP status on
//! its response. Entries are sanitized (http/https only, no credentials,
//! query, or fragment), bounded, and cleared when a new document starts.
//! Callbacks from a previous document or a retired view are inert: they
//! check the generation captured when their resource started.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
};

use glib::object::{Cast as _, ObjectExt as _, ObjectType as _};
use url::Url;
use wpe_webkit::{
    LoadEvent, NetworkError, PolicyDecisionType, ResponsePolicyDecision, WebResource, WebView,
    WebViewExt as _,
};

const MAX_FAILED_REQUESTS: usize = 256;
const MAX_TRACKED_RESOURCES: usize = 1024;

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum FailureKind {
    Http,
    Network,
    Tls,
}

impl FailureKind {
    fn error_str(self) -> Option<&'static str> {
        match self {
            Self::Http => None,
            Self::Network => Some("network"),
            Self::Tls => Some("tls"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct FailedRequest {
    url: String,
    method: String,
    status: Option<u32>,
    kind: FailureKind,
}

#[derive(Clone, Debug)]
struct ResourceInfo {
    fallback_url: Option<String>,
    fallback_method: String,
    generation: u64,
}

#[derive(Default)]
struct State {
    generation: u64,
    entries: Vec<FailedRequest>,
    seen: HashSet<(String, String, Option<u32>, FailureKind)>,
    inflight: HashMap<usize, ResourceInfo>,
    reported: HashSet<usize>,
}

impl State {
    fn begin_document(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.entries.clear();
        self.seen.clear();
        self.inflight.clear();
        self.reported.clear();
    }

    fn invalidate(&mut self) {
        self.begin_document();
    }

    fn track(&mut self, ptr: usize, info: ResourceInfo) -> bool {
        if self.inflight.contains_key(&ptr) {
            return true;
        }
        if self.inflight.len() >= MAX_TRACKED_RESOURCES {
            return false;
        }
        self.inflight.insert(ptr, info);
        true
    }

    fn record(&mut self, failed: FailedRequest) {
        if self.entries.len() >= MAX_FAILED_REQUESTS {
            return;
        }
        let key = (
            failed.url.clone(),
            failed.method.clone(),
            failed.status,
            failed.kind,
        );
        if !self.seen.insert(key) {
            return;
        }
        self.entries.push(failed);
    }

    fn record_http_resource(
        &mut self,
        generation: u64,
        ptr: usize,
        url: &str,
        method: &str,
        status: u32,
    ) {
        if status < 400
            || self.generation != generation
            || !self.inflight.contains_key(&ptr)
            || !self.reported.insert(ptr)
        {
            return;
        }
        if let Some(failed) = http_failure(url, method, status) {
            self.record(failed);
        }
    }

    fn record_failure_resource(
        &mut self,
        generation: u64,
        ptr: usize,
        url: &str,
        method: &str,
        kind: FailureKind,
    ) {
        if self.generation != generation
            || !self.inflight.contains_key(&ptr)
            || !self.reported.insert(ptr)
        {
            return;
        }
        if let Some(failed) = transport_failure(url, method, kind) {
            self.record(failed);
        }
    }

    fn record_http_url(&mut self, url: &str, method: &str, status: u32) {
        if let Some(failed) = http_failure(url, method, status) {
            self.record(failed);
        }
    }

    fn record_failure_url(&mut self, url: &str, method: &str, kind: FailureKind) {
        if let Some(failed) = transport_failure(url, method, kind) {
            self.record(failed);
        }
    }

    fn finish_resource(&mut self, generation: u64, ptr: usize) {
        if self.generation == generation {
            self.inflight.remove(&ptr);
            self.reported.remove(&ptr);
        }
    }
}

pub(super) struct FailedRequests {
    state: Rc<RefCell<State>>,
    handlers: Vec<glib::SignalHandlerId>,
}

impl FailedRequests {
    pub(super) fn connect(web_view: &WebView) -> Self {
        let state = Rc::new(RefCell::new(State::default()));
        let mut handlers = Vec::new();
        {
            let state = state.clone();
            handlers.push(web_view.connect_load_changed(move |_view, event| {
                if matches!(event, LoadEvent::Started | LoadEvent::Committed) {
                    state.borrow_mut().begin_document();
                }
            }));
        }
        {
            let state = state.clone();
            handlers.push(web_view.connect_resource_load_started(
                move |_view, resource, request| {
                    let ptr = resource.as_ptr() as usize;
                    let generation = state.borrow().generation;
                    let info = ResourceInfo {
                        fallback_url: request.uri().map(|uri| uri.to_string()),
                        fallback_method: request
                            .http_method()
                            .map(|method| method.to_string())
                            .unwrap_or_default(),
                        generation,
                    };
                    if !state.borrow_mut().track(ptr, info) {
                        return;
                    }
                    {
                        let state = state.clone();
                        resource.connect_failed(move |resource, error| {
                            let Some(kind) = classify_transport_error(error) else {
                                return;
                            };
                            let (url, method) = resource_target(resource, &state, ptr, generation);
                            state
                                .borrow_mut()
                                .record_failure_resource(generation, ptr, &url, &method, kind);
                        });
                    }
                    {
                        let state = state.clone();
                        resource.connect_failed_with_tls_errors(
                            move |resource, _certificate, _errors| {
                                let (url, method) =
                                    resource_target(resource, &state, ptr, generation);
                                state.borrow_mut().record_failure_resource(
                                    generation,
                                    ptr,
                                    &url,
                                    &method,
                                    FailureKind::Tls,
                                );
                            },
                        );
                    }
                    {
                        let state = state.clone();
                        resource.connect_response_notify(move |resource| {
                            let Some(response) = resource.response() else {
                                return;
                            };
                            let status = response.status_code();
                            if status < 400 {
                                return;
                            }
                            let (fallback_url, method) = resource_fallback(&state, ptr, generation);
                            let url = response
                                .uri()
                                .map(|uri| uri.to_string())
                                .or_else(|| resource.uri().map(|uri| uri.to_string()))
                                .or(fallback_url)
                                .unwrap_or_default();
                            state
                                .borrow_mut()
                                .record_http_resource(generation, ptr, &url, &method, status);
                        });
                    }
                    {
                        let state = state.clone();
                        resource.connect_finished(move |_resource| {
                            state.borrow_mut().finish_resource(generation, ptr);
                        });
                    }
                },
            ));
        }
        {
            let state = state.clone();
            handlers.push(
                web_view.connect_load_failed(move |_view, _event, url, error| {
                    if let Some(kind) = classify_transport_error(error) {
                        state.borrow_mut().record_failure_url(url, "GET", kind);
                    }
                    false
                }),
            );
        }
        {
            let state = state.clone();
            handlers.push(web_view.connect_load_failed_with_tls_errors(
                move |_view, uri, _certificate, _errors| {
                    state
                        .borrow_mut()
                        .record_failure_url(uri, "GET", FailureKind::Tls);
                    false
                },
            ));
        }
        {
            let state = state.clone();
            handlers.push(web_view.connect_decide_policy(
                move |_source, decision, decision_type| {
                    if decision_type == PolicyDecisionType::Response
                        && let Some(response_decision) =
                            decision.downcast_ref::<ResponsePolicyDecision>()
                        && let Some(response) = response_decision.response()
                    {
                        let status = response.status_code();
                        if status >= 400 {
                            let request = response_decision.request();
                            let url = response
                                .uri()
                                .map(|uri| uri.to_string())
                                .or_else(|| {
                                    request
                                        .as_ref()
                                        .and_then(|request| request.uri())
                                        .map(|uri| uri.to_string())
                                })
                                .unwrap_or_default();
                            let method = request
                                .and_then(|request| request.http_method())
                                .map(|method| method.to_string())
                                .unwrap_or_default();
                            state.borrow_mut().record_http_url(&url, &method, status);
                        }
                    }
                    false
                },
            ));
        }
        Self { state, handlers }
    }

    pub(super) fn snapshot_json(&self) -> String {
        entries_to_json(&self.state.borrow().entries)
    }

    pub(super) fn disconnect(&self, web_view: &WebView) {
        self.state.borrow_mut().invalidate();
        for handler in &self.handlers {
            web_view.disconnect(*handler);
        }
    }
}

fn resource_fallback(
    state: &Rc<RefCell<State>>,
    ptr: usize,
    generation: u64,
) -> (Option<String>, String) {
    let state = state.borrow();
    if state.generation != generation {
        return (None, String::new());
    }
    state
        .inflight
        .get(&ptr)
        .map(|info| (info.fallback_url.clone(), info.fallback_method.clone()))
        .unwrap_or((None, String::new()))
}

fn resource_target(
    resource: &WebResource,
    state: &Rc<RefCell<State>>,
    ptr: usize,
    generation: u64,
) -> (String, String) {
    let (fallback_url, method) = resource_fallback(state, ptr, generation);
    let url = resource
        .uri()
        .map(|uri| uri.to_string())
        .or(fallback_url)
        .unwrap_or_default();
    (url, method)
}

fn sanitize_url(raw: &str) -> Option<String> {
    let mut url = Url::parse(raw).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    url.set_username("").ok()?;
    url.set_password(None).ok()?;
    url.set_query(None);
    url.set_fragment(None);
    Some(url.to_string())
}

fn normalize_method(raw: &str) -> String {
    let method = raw.trim();
    if method.is_empty() || !method.bytes().all(|byte| byte.is_ascii_graphic()) {
        return "GET".to_string();
    }
    method.to_ascii_uppercase()
}

fn http_failure(url: &str, method: &str, status: u32) -> Option<FailedRequest> {
    if status < 400 {
        return None;
    }
    Some(FailedRequest {
        url: sanitize_url(url)?,
        method: normalize_method(method),
        status: Some(status),
        kind: FailureKind::Http,
    })
}

fn transport_failure(url: &str, method: &str, kind: FailureKind) -> Option<FailedRequest> {
    Some(FailedRequest {
        url: sanitize_url(url)?,
        method: normalize_method(method),
        status: None,
        kind,
    })
}

fn classify_transport_error(error: &glib::Error) -> Option<FailureKind> {
    if let Some(network) = error.kind::<NetworkError>() {
        return match network {
            NetworkError::Cancelled => None,
            _ => Some(FailureKind::Network),
        };
    }
    let domain = error.domain().to_string();
    if domain.contains("tls") || domain.contains("TLS") {
        Some(FailureKind::Tls)
    } else {
        None
    }
}

fn entries_to_json(entries: &[FailedRequest]) -> String {
    let values: Vec<serde_json::Value> = entries
        .iter()
        .map(|entry| {
            serde_json::json!({
                "url": entry.url,
                "method": entry.method,
                "status": entry.status,
                "error": entry.kind.error_str(),
            })
        })
        .collect();
    serde_json::to_string(&serde_json::Value::Array(values)).unwrap_or_else(|_| "[]".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn http_failures_require_400_and_strip_url_secrets() {
        let raw = "https://user:pass@example.test/missing.png?token=secret#frag";
        assert!(http_failure(raw, "GET", 399).is_none());
        let failed = http_failure(raw, "GET", 400).unwrap();
        assert_eq!(failed.url, "https://example.test/missing.png");
        assert_eq!(failed.method, "GET");
        assert_eq!(failed.status, Some(400));
        assert_eq!(failed.kind, FailureKind::Http);
        assert_eq!(failed.kind.error_str(), None);
        assert!(http_failure("ftp://example.test/missing.png", "GET", 500).is_none());
        assert!(http_failure("data:text/plain,missing", "GET", 500).is_none());
    }

    #[test]
    fn transport_failures_have_null_status_and_typed_error() {
        let network = transport_failure(
            "http://user@example.test/api?key=secret",
            "post",
            FailureKind::Network,
        )
        .unwrap();
        assert_eq!(network.url, "http://example.test/api");
        assert_eq!(network.method, "POST");
        assert_eq!(network.status, None);
        assert_eq!(network.kind.error_str(), Some("network"));

        let tls = transport_failure(
            "https://example.test/secure.png#frag",
            "GET",
            FailureKind::Tls,
        )
        .unwrap();
        assert_eq!(tls.url, "https://example.test/secure.png");
        assert_eq!(tls.status, None);
        assert_eq!(tls.kind.error_str(), Some("tls"));

        assert!(
            transport_failure("file:///tmp/missing.png", "GET", FailureKind::Network).is_none()
        );
    }

    #[test]
    fn snapshot_json_is_array_with_only_public_fields() {
        let entries = vec![
            http_failure("https://example.test/missing.png?token=secret", "GET", 404).unwrap(),
            transport_failure("https://example.test/api", "GET", FailureKind::Network).unwrap(),
        ];
        let json = entries_to_json(&entries);
        assert!(!json.contains("secret"));
        let parsed: serde_json::Value = serde_json::from_str(&json).unwrap();
        let array = parsed.as_array().unwrap();
        assert_eq!(array.len(), 2);
        assert_eq!(array[0]["url"], "https://example.test/missing.png");
        assert_eq!(array[0]["method"], "GET");
        assert_eq!(array[0]["status"], 404);
        assert_eq!(array[0]["error"], serde_json::Value::Null);
        assert_eq!(array[1]["status"], serde_json::Value::Null);
        assert_eq!(array[1]["error"], "network");
        for entry in array {
            assert_eq!(entry.as_object().unwrap().len(), 4);
        }
        assert_eq!(entries_to_json(&[]), "[]");
    }

    #[test]
    fn state_dedupes_bounds_and_drops_stale_generation() {
        let mut state = State::default();
        state.begin_document();
        let generation = state.generation;
        let failed = http_failure("https://example.test/a.png", "GET", 404).unwrap();
        state.record(failed.clone());
        state.record(failed);
        assert_eq!(state.entries.len(), 1);

        let info = ResourceInfo {
            fallback_url: Some("https://example.test/b.png".into()),
            fallback_method: "GET".into(),
            generation,
        };
        assert!(state.track(7, info));
        state.record_http_resource(generation, 7, "https://example.test/b.png", "GET", 500);
        state.record_http_resource(generation, 7, "https://example.test/b.png", "GET", 500);
        assert_eq!(state.entries.len(), 2);
        state.record_http_resource(
            generation.wrapping_add(1),
            7,
            "https://example.test/stale.png",
            "GET",
            500,
        );
        assert_eq!(state.entries.len(), 2);

        state.begin_document();
        assert!(state.entries.is_empty());
        assert!(state.inflight.is_empty());
        assert_eq!(entries_to_json(&state.entries), "[]");

        let mut bounded = State::default();
        for index in 0..300 {
            bounded.record(
                transport_failure(
                    &format!("https://example.test/{index}"),
                    "GET",
                    FailureKind::Network,
                )
                .unwrap(),
            );
        }
        assert_eq!(bounded.entries.len(), MAX_FAILED_REQUESTS);
    }

    #[test]
    fn transport_classification_accepts_network_and_rejects_cancelled_and_policy() {
        assert_eq!(
            classify_transport_error(&glib::Error::new(NetworkError::Transport, "transport")),
            Some(FailureKind::Network)
        );
        assert_eq!(
            classify_transport_error(&glib::Error::new(NetworkError::Failed, "failed")),
            Some(FailureKind::Network)
        );
        assert_eq!(
            classify_transport_error(&glib::Error::new(NetworkError::Cancelled, "cancelled")),
            None
        );
        assert_eq!(
            classify_transport_error(&glib::Error::new(
                wpe_webkit::PolicyError::CannotShowUri,
                "policy",
            )),
            None
        );
    }

    #[test]
    fn sanitize_and_method_normalization() {
        assert_eq!(
            sanitize_url("https://user:pass@Example.TEST/Path?q=1#frag").as_deref(),
            Some("https://example.test/Path")
        );
        assert_eq!(sanitize_url("about:blank"), None);
        assert_eq!(normalize_method(""), "GET");
        assert_eq!(normalize_method("post"), "POST");
        assert_eq!(normalize_method("bad method"), "GET");
    }
}
