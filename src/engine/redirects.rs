//! Logs the redirects of Agent tabs, so a sign-in that ends on the wrong page can be examined.
//! The lines have no query, because it can contain a secret.
use glib::object::ObjectExt as _;
use wpe_webkit::{URIResponse, WebResource, WebView, WebViewExt as _};

use super::TabId;
use super::failed_requests::public_url;

pub(super) fn log(tab: TabId, view: &WebView) {
    view.connect_resource_load_started(move |view, resource, _| {
        if view.main_resource().as_ref() == Some(resource) {
            log_redirects(tab, resource);
        }
        log_sentry_session(tab, view, resource);
    });
}

fn log_redirects(tab: TabId, resource: &WebResource) {
    // The generated binding expects a response also for a request that is no redirect.
    resource.connect_local("sent-request", false, move |values| {
        let resource = values[0].get::<WebResource>().ok()?;
        let response = values[2].get::<Option<URIResponse>>().ok()??;
        let from = response.uri().as_deref().and_then(public_url)?;
        let to = resource.uri().as_deref().and_then(public_url)?;
        let status = response.status_code();
        log::info!("tab {tab}: {status} from {from} to {to}");
        None
    });
}

/// Temporary: finds the answer that replaces the sign-in state of sentry.io. Remove it when the
/// cause is known. It logs only the length of the cookie.
fn log_sentry_session(tab: TabId, view: &WebView, resource: &WebResource) {
    // The cookie manager crashes if it is dropped after its session, so no closure keeps it.
    let view = view.downgrade();
    let log_cookie = move |step: &'static str, uri: Option<glib::GString>| {
        let Some(url) = uri.as_deref().and_then(public_url) else {
            return;
        };
        let host = url.split('/').nth(2).unwrap_or_default();
        if host != "sentry.io" && !host.ends_with(".sentry.io") {
            return;
        }
        let session = view.upgrade().and_then(|view| view.network_session());
        let Some(manager) = session.and_then(|session| session.cookie_manager()) else {
            return;
        };
        let time = unix_millis();
        manager.cookies(&url.clone(), gio::Cancellable::NONE, move |cookies| {
            let mut lengths = Vec::new();
            for mut cookie in cookies.unwrap_or_default() {
                if cookie.name().as_deref() == Some("session") {
                    let length = cookie.value().map_or(0, |value| value.len());
                    lengths.push((cookie.domain(), length));
                }
            }
            log::info!("tab {tab}: {time} {step} {url}: session {lengths:?}");
        });
    };
    log_cookie("start", resource.uri());
    let log_finished = log_cookie.clone();
    let log_failed = log_cookie.clone();
    resource.connect_local("sent-request", false, move |values| {
        let response = values[2].get::<Option<URIResponse>>().ok()?;
        log_cookie("sent", response.and_then(|response| response.uri()));
        None
    });
    resource.connect_finished(move |resource| log_finished("finished", resource.uri()));
    resource.connect_failed(move |resource, _| log_failed("failed", resource.uri()));
}

fn unix_millis() -> u128 {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH);
    now.map_or(0, |time| time.as_millis())
}
