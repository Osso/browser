//! Snapshot the main document's connection on the WebKit thread.

use futures::channel::mpsc::UnboundedSender;
use gio::prelude::{ObjectExt as _, TlsCertificateExt as _};
use url::{Origin, Url};
use wpe_webkit::{LoadEvent, TLSErrorsPolicy, WebView, WebViewExt as _};

use super::{Event, TabId, emit_event};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum SiteConnection {
    #[default]
    Unavailable,
    Internal,
    Site(Origin, Transport),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Transport {
    Unavailable,
    Http,
    Verified(Certificate),
    Rejected(Certificate),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Certificate {
    pub subject: Option<String>,
    pub issuer: Option<String>,
    pub valid_from: Option<String>,
    pub valid_until: Option<String>,
}

impl SiteConnection {
    /// The address can change before a new document commits. Never show one
    /// origin's connection information for another, even between engine events.
    pub(crate) fn for_address(&self, address: &str) -> Self {
        let Ok(url) = Url::parse(address) else {
            return Self::Unavailable;
        };
        match self {
            Self::Site(origin, _) if *origin == url.origin() => self.clone(),
            Self::Internal if is_local(&url) => Self::Internal,
            _ => Self::Unavailable,
        }
    }
}

impl Certificate {
    fn read(cert: &gio::TlsCertificate) -> Self {
        Self {
            subject: cert.subject_name().map(String::from),
            issuer: cert.issuer_name().map(String::from),
            valid_from: cert.not_valid_before().and_then(format_date),
            valid_until: cert.not_valid_after().and_then(format_date),
        }
    }
}

fn format_date(date: glib::DateTime) -> Option<String> {
    let utc = date.to_utc().ok()?;
    utc.format("%Y-%m-%d %H:%M:%S UTC").ok().map(String::from)
}

fn is_local(url: &Url) -> bool {
    matches!(url.scheme(), "about" | "file" | "data")
}

fn committed_connection(
    url: &Url,
    tls: Option<(Certificate, gio::TlsCertificateFlags)>,
    strict_tls: bool,
    http_response: bool,
) -> SiteConnection {
    let transport = match url.scheme() {
        "http" if http_response => Transport::Http,
        "http" => Transport::Unavailable,
        "https" => match tls {
            Some((cert, errors)) if !errors.is_empty() => Transport::Rejected(cert),
            Some((cert, _)) if strict_tls => Transport::Verified(cert),
            _ => Transport::Unavailable,
        },
        _ if is_local(url) => return SiteConnection::Internal,
        _ => return SiteConnection::Unavailable,
    };
    SiteConnection::Site(url.origin(), transport)
}

fn read_committed_connection(view: &WebView) -> SiteConnection {
    let Some(url) = view.uri().and_then(|uri| Url::parse(&uri).ok()) else {
        return SiteConnection::Unavailable;
    };
    let tls = view
        .tls_info()
        .map(|(cert, errors)| (Certificate::read(&cert), errors));
    // WebKit does not vouch for TLS when verification errors can be ignored.
    let strict_tls = view
        .network_session()
        .is_some_and(|session| session.tls_errors_policy() == TLSErrorsPolicy::Fail);
    let http_response = url.scheme() == "http" && has_http_response(view, &url);
    committed_connection(&url, tls, strict_tls, http_response)
}

fn has_http_response(view: &WebView, url: &Url) -> bool {
    let Some(response) = view
        .main_resource()
        .and_then(|resource| resource.response())
    else {
        return false;
    };
    response.status_code() >= 100
        && response
            .uri()
            .and_then(|uri| Url::parse(&uri).ok())
            .is_some_and(|response_url| response_url.origin() == url.origin())
}

pub(super) struct ConnectionSignals([glib::SignalHandlerId; 3]);

impl ConnectionSignals {
    pub(super) fn disconnect(self, view: &WebView) {
        for id in self.0 {
            view.disconnect(id);
        }
    }
}

pub(super) fn connect_signals(
    tab: TabId,
    view: &WebView,
    events: &UnboundedSender<Event>,
) -> ConnectionSignals {
    let tx = events.clone();
    let load = view.connect_load_changed(move |view, event| {
        let connection = match event {
            LoadEvent::Started => SiteConnection::Unavailable,
            LoadEvent::Committed => read_committed_connection(view),
            _ => return,
        };
        publish(&tx, tab, connection);
    });
    let tx = events.clone();
    let rejection = view.connect_load_failed_with_tls_errors(move |_, uri, cert, _| {
        if let Ok(url) = Url::parse(uri) {
            let status = Transport::Rejected(Certificate::read(cert));
            publish(&tx, tab, SiteConnection::Site(url.origin(), status));
        }
        false // Let WebKit handle the failure and show its normal error page.
    });
    let tx = events.clone();
    let terminated = view.connect_web_process_terminated(move |_, _| {
        publish(&tx, tab, SiteConnection::Unavailable);
    });
    publish(events, tab, SiteConnection::Unavailable);
    ConnectionSignals([load, rejection, terminated])
}

fn publish(events: &UnboundedSender<Event>, tab: TabId, connection: SiteConnection) {
    // Origins and certificate names may be from a private window. Do not log.
    emit_event(events, Event::SiteConnection { tab, connection });
}

#[cfg(test)]
mod tests {
    use super::*;
    use gio::TlsCertificateFlags;

    #[test]
    fn https_requires_webkit_certificate_evidence_under_strict_policy() {
        let url = Url::parse("https://localhost:8443/secured").unwrap();
        let cert = Certificate {
            subject: Some("CN=localhost".into()),
            issuer: Some("CN=Fixture CA".into()),
            valid_from: Some("2026-01-01 00:00:00 UTC".into()),
            valid_until: Some("2027-01-01 00:00:00 UTC".into()),
        };
        let expected = |status| SiteConnection::Site(url.origin(), status);
        let clean = Some((cert.clone(), TlsCertificateFlags::empty()));
        let expired = Some((cert.clone(), TlsCertificateFlags::EXPIRED));
        assert_eq!(
            committed_connection(&url, None, true, false),
            expected(Transport::Unavailable)
        );
        assert_eq!(
            committed_connection(&url, clean.clone(), false, false),
            expected(Transport::Unavailable)
        );
        assert_eq!(
            committed_connection(&url, clean, true, false),
            expected(Transport::Verified(cert.clone()))
        );
        assert_eq!(
            committed_connection(&url, expired, true, false),
            expected(Transport::Rejected(cert))
        );
    }

    #[test]
    fn http_requires_a_response_and_internal_pages_have_no_site_connection() {
        let url = Url::parse("http://127.0.0.1:8000/index.html").unwrap();
        assert_eq!(
            committed_connection(&url, None, true, true),
            SiteConnection::Site(url.origin(), Transport::Http)
        );
        assert_eq!(
            committed_connection(&url, None, true, false),
            SiteConnection::Site(url.origin(), Transport::Unavailable)
        );
        let internal = Url::parse("about:blank").unwrap();
        assert_eq!(
            committed_connection(&internal, None, true, false),
            SiteConnection::Internal
        );
    }

    #[test]
    fn same_document_paths_can_keep_connection_details_but_origins_cannot() {
        let url = Url::parse("http://localhost:8000/a").unwrap();
        let page = committed_connection(&url, None, true, true);
        assert_eq!(page.for_address("http://localhost:8000/b#frag"), page);
        for different in [
            "http://localhost:8001/a",
            "http://127.0.0.1:8000/a",
            "https://localhost:8000/a",
        ] {
            assert_eq!(page.for_address(different), SiteConnection::Unavailable);
        }
    }
}
