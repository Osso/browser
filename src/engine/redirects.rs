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
        log::debug!("tab {tab}: {status} from {from} to {to}");
        None
    });
}
