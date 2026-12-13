//! Snapshot the main document's connection on the WebKit thread.

use std::{cell::RefCell, rc::Rc};

use futures::channel::mpsc::UnboundedSender;
use gio::prelude::{ObjectExt as _, TlsCertificateExt as _};
use url::{Origin, Url};
use wpe_webkit::{LoadEvent, TLSErrorsPolicy, WebView, WebViewExt as _};

use super::{Event, TabId, emit_event};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum SiteConnection {
    #[default]
    Unavailable,
    Internal,
    Site(Origin, Transport),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Transport {
    Unavailable,
    Http,
    Verified(Box<Certificate>),
    Rejected {
        cert: Box<Certificate>,
        uri: String,
        trust_available: bool,
        root_pem: Option<String>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Certificate {
    pub subject: Option<String>,
    pub issuer: Option<String>,
    pub valid_from: Option<String>,
    pub valid_until: Option<String>,
    pub sha256: Option<String>,
}

impl SiteConnection {
    /// The address can change before a new document commits. Never show one
    /// origin's connection information for another, even between engine events.
    pub(crate) fn for_address(&self, address: &str) -> Self {
        let Ok(url) = Url::parse(address) else {
            return Self::Unavailable;
        };
        match self {
            Self::Site(_, Transport::Rejected { uri, .. }) if uri == address => self.clone(),
            Self::Site(_, Transport::Rejected { .. }) => Self::Unavailable,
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
            sha256: cert
                .certificate()
                .map(|der| super::certificate_exceptions::fingerprint(&der)),
        }
    }
}

pub(super) fn format_date(date: glib::DateTime) -> Option<String> {
    let utc = date.to_utc().ok()?;
    utc.format("%Y-%m-%d %H:%M:%S UTC").ok().map(String::from)
}

fn tls_host(url: &Url) -> Option<String> {
    let host = url.host_str()?;
    Some(
        host.strip_prefix('[')
            .and_then(|host| host.strip_suffix(']'))
            .unwrap_or(host)
            .to_owned(),
    )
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
            Some((cert, errors)) if !errors.is_empty() => Transport::Rejected {
                cert: Box::new(cert),
                uri: url.as_str().to_owned(),
                trust_available: false,
                root_pem: None,
            },
            Some((cert, _)) if strict_tls => Transport::Verified(Box::new(cert)),
            _ => Transport::Unavailable,
        },
        _ if is_local(url) => return SiteConnection::Internal,
        _ => return SiteConnection::Unavailable,
    };
    SiteConnection::Site(url.origin(), transport)
}

fn read_committed_connection(view: &WebView, rejection: Option<&RejectedLoad>) -> SiteConnection {
    let Some(url) = view_url(view) else {
        return SiteConnection::Unavailable;
    };
    let tls = view
        .tls_info()
        .map(|(cert, errors)| (Certificate::read(&cert), errors));
    // WebKit does not vouch for TLS when verification errors can be ignored.
    let strict_tls = view
        .network_session()
        .is_some_and(|session| session.tls_errors_policy() == TLSErrorsPolicy::Fail);
    let has_response = has_network_response(view, &url);
    // Origins may be private; log only which inputs decided the connection.
    log::debug!(
        "committed connection: tls={} strict={strict_tls} response={has_response} rejection={}",
        tls.is_some(),
        rejection.is_some_and(|error| error.url == url),
    );
    if tls.is_none()
        && !has_response
        && let Some(rejection) = rejection.filter(|error| error.url == url)
    {
        return rejection.connection();
    }
    committed_connection(&url, tls, strict_tls, has_response)
}

fn view_url(view: &WebView) -> Option<Url> {
    Url::parse(&view.uri()?).ok()
}

fn has_network_response(view: &WebView, url: &Url) -> bool {
    let Some(response) = view
        .main_resource()
        .and_then(|resource| resource.response())
    else {
        return false;
    };
    is_network_response(response.status_code(), response.uri().as_deref(), url)
}

/// Non-network loads report status 0; a redirect elsewhere answers a different origin.
fn is_network_response(status: u32, response_uri: Option<&str>, url: &Url) -> bool {
    status >= 100
        && response_uri
            .and_then(|uri| Url::parse(uri).ok())
            .is_some_and(|response_url| response_url.origin() == url.origin())
}

struct RejectedLoad {
    url: Url,
    uri: String,
    cert: Certificate,
    tls_certificate: gio::TlsCertificate,
    errors: gio::TlsCertificateFlags,
    trust_available: bool,
    started_error_page: bool,
}

impl RejectedLoad {
    fn connection(&self) -> SiteConnection {
        SiteConnection::Site(
            self.url.origin(),
            Transport::Rejected {
                cert: Box::new(self.cert.clone()),
                uri: self.uri.clone(),
                trust_available: self.trust_available,
                root_pem: if self.trust_available {
                    super::host_root::presented_root(&self.tls_certificate)
                } else {
                    None
                },
            },
        )
    }

    fn start_error_page(&mut self, url: Option<&Url>) -> bool {
        start_error_page(&self.url, &mut self.started_error_page, url)
    }
}

pub(super) struct ConnectionSignals {
    handlers: [glib::SignalHandlerId; 3],
    rejected_load: Rc<RefCell<Option<RejectedLoad>>>,
    allow_trust: bool,
}

impl ConnectionSignals {
    pub(super) fn trust_rejected_certificate(
        &self,
        view: &WebView,
        sessions: &super::sessions::Sessions,
        uri: &str,
        sha256: &str,
        root_pem: Option<&str>,
    ) -> anyhow::Result<bool> {
        if !self.allow_trust || view.uri().as_deref() != Some(uri) {
            return Ok(false);
        }
        let rejected = self.rejected_load.borrow();
        let Some(rejected) = rejected.as_ref().filter(|rejected| {
            rejected_matches(uri, sha256, &rejected.uri, rejected.cert.sha256.as_deref())
        }) else {
            return Ok(false);
        };
        let Some(host) = tls_host(&rejected.url) else {
            return Ok(false);
        };
        let Some(session) = view.network_session() else {
            return Ok(false);
        };
        if !sessions.iter().any(|network| *network == session) {
            return Ok(false);
        }
        if root_pem.is_some() {
            anyhow::ensure!(
                rejected.errors == gio::TlsCertificateFlags::UNKNOWN_CA,
                "Root approval cannot override other certificate errors"
            );
        }
        sessions.approve_certificate(&host, &rejected.tls_certificate, root_pem)?;
        Ok(true)
    }

    pub(super) fn disconnect(self, view: &WebView) {
        for id in self.handlers {
            view.disconnect(id);
        }
    }
}

pub(super) fn connect_signals(
    tab: TabId,
    view: &WebView,
    events: &UnboundedSender<Event>,
    allow_trust: bool,
) -> ConnectionSignals {
    let rejected_load = Rc::new(RefCell::new(None));
    let tx = events.clone();
    let pending = rejected_load.clone();
    let load = view.connect_load_changed(move |view, event| {
        if event == LoadEvent::Committed {
            emit_event(&tx, Event::PageStarted { tab });
        }
        if let Some(connection) = track_load(view, event, &mut pending.borrow_mut()) {
            publish(&tx, tab, connection);
        }
    });
    let tx = events.clone();
    let pending = rejected_load.clone();
    let rejection = view.connect_load_failed_with_tls_errors(move |view, uri, cert, errors| {
        let Ok(url) = Url::parse(uri) else {
            return false;
        };
        let Some(host) = tls_host(&url) else {
            return false;
        };
        if allow_trust
            && errors == gio::TlsCertificateFlags::UNKNOWN_CA
            && retry_verified_renewal(view, uri, &host, cert)
        {
            return true;
        }
        let failure = RejectedLoad {
            url,
            errors,
            uri: uri.to_owned(),
            cert: Certificate::read(cert),
            tls_certificate: cert.clone(),
            trust_available: allow_trust,
            started_error_page: false,
        };
        log::debug!("tab {tab}: load failed with TLS errors {errors:?}");
        publish(&tx, tab, failure.connection());
        pending.replace(Some(failure));
        let html = super::tls_error_page::render(&host, tls_error_reason(errors));
        view.load_alternate_html(&html, uri, None);
        true
    });
    let tx = events.clone();
    let pending = rejected_load.clone();
    let terminated = view.connect_web_process_terminated(move |_, reason| {
        log::warn!("tab {tab}: web process terminated: {reason:?}");
        emit_event(&tx, Event::PageStopped { tab });
        pending.take();
        publish(&tx, tab, SiteConnection::Unavailable);
    });
    publish(events, tab, SiteConnection::Unavailable);
    ConnectionSignals {
        handlers: [load, rejection, terminated],
        rejected_load,
        allow_trust,
    }
}

// WebKit accepts a specific leaf per network session, never the root itself.
// Validate each new leaf before retrying the failed main document.
fn retry_verified_renewal(
    view: &WebView,
    uri: &str,
    host: &str,
    cert: &gio::TlsCertificate,
) -> bool {
    let Some(network) = view.network_session() else {
        return false;
    };
    match super::certificate_exceptions::verifies_renewal(host, cert) {
        Ok(true) => {
            network.allow_tls_certificate_for_host(cert, host);
            view.load_uri(uri);
            true
        }
        Ok(false) => false,
        Err(error) => {
            log::error!("Cannot load host CA approvals: {error:#}");
            false
        }
    }
}

fn tls_error_reason(errors: gio::TlsCertificateFlags) -> &'static str {
    use gio::TlsCertificateFlags as Flags;

    if errors.contains(Flags::REVOKED) {
        "The certificate has been revoked."
    } else if errors.contains(Flags::EXPIRED) {
        "The certificate has expired."
    } else if errors.contains(Flags::NOT_ACTIVATED) {
        "The certificate is not valid yet."
    } else if errors.contains(Flags::BAD_IDENTITY) {
        "The certificate does not match this site's hostname."
    } else if errors.contains(Flags::UNKNOWN_CA) {
        "The certificate was issued by an authority this browser does not recognize."
    } else if errors.contains(Flags::INSECURE) {
        "The certificate uses insecure cryptography."
    } else {
        "The browser could not verify the certificate."
    }
}

fn rejected_matches(
    uri: &str,
    fingerprint: &str,
    rejected_uri: &str,
    rejected_fingerprint: Option<&str>,
) -> bool {
    uri == rejected_uri && Some(fingerprint) == rejected_fingerprint
}

fn start_error_page(failed_url: &Url, started: &mut bool, url: Option<&Url>) -> bool {
    if *started || url != Some(failed_url) {
        return false;
    }
    *started = true;
    true
}

fn track_load(
    view: &WebView,
    event: LoadEvent,
    rejected_load: &mut Option<RejectedLoad>,
) -> Option<SiteConnection> {
    match event {
        LoadEvent::Started => {
            // WebKit commits our alternate document at the failing URL.
            // Keep the certificate until another navigation starts.
            let started_error_page = rejected_load
                .as_mut()
                .is_some_and(|error| error.start_error_page(view_url(view).as_ref()));
            if !started_error_page {
                *rejected_load = None;
            }
            log::debug!("load started: keeps certificate rejection={started_error_page}");
            Some(SiteConnection::Unavailable)
        }
        LoadEvent::Redirected => {
            *rejected_load = None;
            Some(SiteConnection::Unavailable)
        }
        LoadEvent::Committed => Some(read_committed_connection(view, rejected_load.as_ref())),
        _ => None,
    }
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
    fn certificate_dates_are_shown_in_utc() {
        let paris = glib::DateTime::from_iso8601("2026-03-01T01:30:05+02:00", None).unwrap();
        assert_eq!(
            format_date(paris).as_deref(),
            Some("2026-02-28 23:30:05 UTC")
        );
    }

    #[test]
    fn only_a_network_status_from_the_same_origin_counts_as_a_response() {
        let url = Url::parse("https://example.test/page").unwrap();
        let same = Some("https://example.test/other");
        assert!(is_network_response(200, same, &url));
        assert!(is_network_response(100, same, &url));
        assert!(!is_network_response(99, same, &url));
        assert!(!is_network_response(0, same, &url));
        assert!(!is_network_response(
            200,
            Some("https://other.test/page"),
            &url
        ));
        assert!(!is_network_response(
            200,
            Some("http://example.test/page"),
            &url
        ));
        assert!(!is_network_response(200, Some("not a url"), &url));
        assert!(!is_network_response(200, None, &url));
    }

    #[test]
    fn https_requires_webkit_certificate_evidence_under_strict_policy() {
        let url = Url::parse("https://localhost:8443/secured").unwrap();
        let cert = Certificate {
            subject: Some("CN=localhost".into()),
            issuer: Some("CN=Fixture CA".into()),
            valid_from: Some("2026-01-01 00:00:00 UTC".into()),
            valid_until: Some("2027-01-01 00:00:00 UTC".into()),
            sha256: Some("00:11".into()),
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
            expected(Transport::Verified(Box::new(cert.clone())))
        );
        assert_eq!(
            committed_connection(&url, expired, true, false),
            expected(Transport::Rejected {
                cert: Box::new(cert),
                uri: url.as_str().to_owned(),
                trust_available: false,
                root_pem: None,
            })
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
        for local in ["about:blank", "file:///tmp/page.html", "data:text/plain,hi"] {
            let internal = Url::parse(local).unwrap();
            assert_eq!(
                committed_connection(&internal, None, true, false),
                SiteConnection::Internal,
                "{local}"
            );
            // A pending local address keeps the internal state; a web address does not.
            assert_eq!(
                SiteConnection::Internal.for_address(local),
                SiteConnection::Internal
            );
        }
        assert_eq!(
            SiteConnection::Internal.for_address("https://example.com/"),
            SiteConnection::Unavailable
        );
        // Other schemes are neither internal pages nor web sites.
        let other = Url::parse("ftp://example.com/file").unwrap();
        assert_eq!(
            committed_connection(&other, None, true, true),
            SiteConnection::Unavailable
        );
    }

    #[test]
    fn only_the_first_same_url_error_page_can_keep_a_failed_certificate() {
        let url = Url::parse("https://localhost:8443/failed").unwrap();
        let unrelated = Url::parse("https://localhost:8443/unrelated").unwrap();
        let mut started = false;
        assert!(!start_error_page(&url, &mut started, Some(&unrelated)));
        assert!(start_error_page(&url, &mut started, Some(&url)));
        assert!(!start_error_page(&url, &mut started, Some(&url)));
    }

    #[test]
    fn tls_error_page_explains_webkit_certificate_flags() {
        use gio::TlsCertificateFlags as Flags;

        assert_eq!(
            tls_error_reason(Flags::UNKNOWN_CA),
            "The certificate was issued by an authority this browser does not recognize."
        );
        assert_eq!(
            tls_error_reason(Flags::EXPIRED),
            "The certificate has expired."
        );
        assert_eq!(
            tls_error_reason(Flags::BAD_IDENTITY),
            "The certificate does not match this site's hostname."
        );
        assert_eq!(
            tls_error_reason(Flags::empty()),
            "The browser could not verify the certificate."
        );
        assert_eq!(
            tls_error_reason(Flags::NOT_ACTIVATED),
            "The certificate is not valid yet."
        );
        assert_eq!(
            tls_error_reason(Flags::INSECURE),
            "The certificate uses insecure cryptography."
        );
        // Revocation is reported before every other problem.
        assert_eq!(
            tls_error_reason(Flags::REVOKED | Flags::EXPIRED | Flags::UNKNOWN_CA),
            "The certificate has been revoked."
        );
    }

    #[test]
    fn rejected_certificate_action_requires_the_exact_failed_uri_and_fingerprint() {
        let failed_uri = "https://localhost:8443/path?query=1";
        let fingerprint = "AA:BB";
        assert!(rejected_matches(
            failed_uri,
            fingerprint,
            failed_uri,
            Some(fingerprint)
        ));
        assert!(!rejected_matches(
            "https://localhost:8443/other?query=1",
            fingerprint,
            failed_uri,
            Some(fingerprint)
        ));
        assert!(!rejected_matches(
            failed_uri,
            "AA:CC",
            failed_uri,
            Some(fingerprint)
        ));
        assert!(!rejected_matches(failed_uri, fingerprint, failed_uri, None));

        let url = Url::parse(failed_uri).unwrap();
        let rejected = SiteConnection::Site(
            url.origin(),
            Transport::Rejected {
                cert: Box::new(Certificate {
                    subject: None,
                    issuer: None,
                    valid_from: None,
                    valid_until: None,
                    sha256: Some(fingerprint.into()),
                }),
                uri: failed_uri.into(),
                trust_available: true,
                root_pem: None,
            },
        );
        assert_eq!(rejected.for_address(failed_uri), rejected);
        assert_eq!(
            rejected.for_address("https://localhost:8443/other?query=1"),
            SiteConnection::Unavailable
        );
    }

    #[test]
    fn tls_host_removes_ipv6_brackets() {
        let ipv6 = Url::parse("https://[::1]:8443/").unwrap();
        assert_eq!(tls_host(&ipv6).as_deref(), Some("::1"));
        let hostname = Url::parse("https://localhost:8443/").unwrap();
        assert_eq!(tls_host(&hostname).as_deref(), Some("localhost"));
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
