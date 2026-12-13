use std::{path::PathBuf, rc::Rc};

use gpui_kit::base::Popover;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use url::Origin;

use super::{Toolbar, ToolbarEvent, style, toolbar_icon};
use crate::ca_store::{self, Authority};
use crate::engine::{
    TabId,
    site_connection::{Certificate, SiteConnection, Transport},
};

const LOCK_ICON: &[u8] = include_bytes!("../../../assets/icons/toolbar-lock.svg");
const SHIELD_ICON: &[u8] = include_bytes!("../../../assets/icons/toolbar-shield.svg");
const POPUP_WIDTH: f32 = 336.;
const LABEL: &str = "Site information";
const SCOPE: &str = if cfg!(feature = "containers") {
    "normal windows and containers"
} else {
    "normal windows"
};

#[derive(Default)]
enum RootReview {
    #[default]
    Idle,
    Loading,
    Ready(Authority),
    Failed(String),
}

#[derive(Clone, Default)]
pub(super) struct SiteInfo {
    connection: SiteConnection,
    tab: Option<TabId>,
    open: bool,
    review: Rc<RootReview>,
}

impl SiteInfo {
    pub(super) fn set_connection(&mut self, tab: TabId, connection: SiteConnection) -> bool {
        if self.tab == Some(tab) && self.connection == connection {
            return false;
        }
        self.set_open(false);
        self.tab = Some(tab);
        self.connection = connection;
        true
    }

    fn set_open(&mut self, open: bool) {
        self.open = open;
        if !open {
            self.review = Rc::default();
        }
    }

    // Each state has a unique identity, even after reopening the same rejected URI.
    fn transition(&mut self, expected: &Rc<RootReview>, next: RootReview) -> bool {
        if !self.open || !Rc::ptr_eq(&self.review, expected) {
            return false;
        }
        self.review = Rc::new(next);
        true
    }

    fn finish_review(
        &mut self,
        pending: &Rc<RootReview>,
        result: Result<Option<Authority>, String>,
    ) -> bool {
        let next = match result {
            Ok(Some(root)) => RootReview::Ready(root),
            Ok(None) => RootReview::Idle,
            Err(error) => RootReview::Failed(error),
        };
        self.transition(pending, next)
    }

    fn confirm(&mut self, displayed: &Rc<RootReview>) -> Option<ToolbarEvent> {
        let root_pem = match displayed.as_ref() {
            RootReview::Idle => None,
            RootReview::Ready(root) => Some(root.pem.clone()),
            RootReview::Loading | RootReview::Failed(_) => return None,
        };
        let (tab, uri, sha256, _) = rejected_trust_action(&self.connection, self.tab)?;
        if !self.transition(displayed, RootReview::Idle) {
            return None;
        }
        if root_pem.is_some() {
            self.open = false;
        }
        Some(ToolbarEvent::TrustRejectedCertificate {
            tab,
            uri,
            sha256,
            root_pem,
        })
    }
}

fn load_root(
    presented: Option<&str>,
    choose_file: impl FnOnce() -> Result<Option<PathBuf>, String>,
) -> Result<Option<Authority>, String> {
    let result = if let Some(pem) = presented {
        ca_store::parse_authority(pem)
    } else {
        let Some(path) = choose_file()? else {
            return Ok(None);
        };
        ca_store::inspect(&path)
    };
    result
        .map(Some)
        .map_err(|error| format!("Cannot review CA root: {error:#}"))
}

impl Toolbar {
    fn start_root_review(&mut self, displayed: &Rc<RootReview>, cx: &mut Context<Self>) {
        let SiteConnection::Site(_, Transport::Rejected { root_pem, .. }) =
            &self.site_info.connection
        else {
            return;
        };
        let pem = root_pem.clone();
        if !self.site_info.transition(displayed, RootReview::Loading) {
            return;
        }
        cx.notify();
        let pending = self.site_info.review.clone();
        let task = cx.background_executor().spawn(async move {
            load_root(
                pem.as_deref(),
                crate::browser::config_page::choose_certificate_file,
            )
        });
        cx.spawn(async move |toolbar, cx| {
            let result = task.await;
            let _ = toolbar.update(cx, |toolbar, cx| {
                if toolbar.site_info.finish_review(&pending, result) {
                    cx.notify();
                }
            });
        })
        .detach();
    }

    pub(super) fn render_site_info(&self, cx: &mut Context<Self>) -> Popover {
        let icon = match self.site_info.connection {
            SiteConnection::Site(_, Transport::Verified(_)) => LOCK_ICON,
            _ => SHIELD_ICON,
        };
        let toolbar = cx.weak_entity();
        let site_info_toolbar = toolbar.clone();
        let info = self.site_info.clone();
        Popover::new("site-information")
            .flex_none()
            .offset(style::scaled_px(5.))
            .open(info.open)
            .on_open_change(move |&open, _, cx| {
                let _ = toolbar.update(cx, |toolbar, cx| {
                    toolbar.site_info.set_open(open);
                    cx.notify();
                });
            })
            .trigger_with(move |open, _, _| site_info_button(icon, open).into_any_element())
            .content(move |_, window, _| {
                render_connection(&info, window.viewport_size(), site_info_toolbar)
            })
    }
}

fn site_info_button(icon: &'static [u8], open: bool) -> Button {
    Button::new("site-information-button")
        .ghost()
        .w(style::scaled_px(
            style::ADDRESS_ICON + style::ADDRESS_ICON_GAP / 2.,
        ))
        .h(style::scaled_px(style::ADDRESS_HEIGHT - 4.))
        .p_0()
        .cursor_pointer()
        .accessibility_label(LABEL)
        .aria_expanded(open)
        .tooltip(LABEL)
        .child(toolbar_icon(
            icon,
            style::ADDRESS_ICON,
            rgb(style::SECURITY_ICON_FG),
        ))
}

fn popup_frame(viewport: Size<Pixels>) -> Div {
    let w = style::scaled_px(POPUP_WIDTH).min(viewport.width);
    div()
        .w(w)
        .rounded(style::scaled_px(9.))
        .border_1()
        .border_color(style::indent_line())
        .bg(style::frame_bg())
        .text_color(style::toolbar_fg())
        .text_size(style::scaled_px(13.))
        .p(style::scaled_px(12.))
        .shadow_lg()
        .flex()
        .flex_col()
        .gap(style::scaled_px(5.))
}

fn render_connection(info: &SiteInfo, viewport: Size<Pixels>, toolbar: WeakEntity<Toolbar>) -> Div {
    let (status, site) = match &info.connection {
        SiteConnection::Unavailable => ("Connection information is unavailable.", None),
        SiteConnection::Internal => ("This page does not use a site connection.", None),
        SiteConnection::Site(origin, transport) => (transport_message(transport), Some(origin)),
    };
    let popup = popup_frame(viewport)
        .child(div().font_weight(FontWeight::SEMIBOLD).child(LABEL))
        .when_some(site.and_then(site_hostname), |popup, hostname| {
            popup.child(detail_row("Hostname", &hostname))
        });
    let action = rejected_trust_action(&info.connection, info.tab);
    if action.is_some() && !matches!(info.review.as_ref(), RootReview::Idle) {
        return render_review(popup, info.review.clone(), toolbar, viewport.height);
    }
    popup
        .child(div().child(status))
        .children(certificate_details(&info.connection))
        .when_some(action, |popup, (_, _, _, hostname)| {
            render_trust_actions(popup, hostname, info.review.clone(), toolbar)
        })
}

fn render_trust_actions(
    popup: Div,
    hostname: String,
    displayed: Rc<RootReview>,
    toolbar: WeakEntity<Toolbar>,
) -> Div {
    let review = Button::new("review-ca-root")
        .outline()
        .label("Review CA root…")
        .on_click({
            let toolbar = toolbar.clone();
            let displayed = displayed.clone();
            move |_, _, cx| {
                let _ = toolbar.update(cx, |toolbar, cx| toolbar.start_root_review(&displayed, cx));
            }
        });
    popup
        .child(trust_button(displayed, toolbar))
        .child(
            div()
                .text_color(rgb(style::ADDRESS_DETAIL_FG))
                .text_size(style::scaled_px(12.))
                .child(format!(
                    "Trusts only this certificate for {hostname} across {SCOPE}. Saved until removed in about:certificates."
                )),
        )
        .child(review)
}

fn trust_button(displayed: Rc<RootReview>, toolbar: WeakEntity<Toolbar>) -> Button {
    let button = if matches!(displayed.as_ref(), RootReview::Ready(_)) {
        Button::new("trust-root-for-host").label("Trust root for this host")
    } else {
        Button::new("trust-rejected-certificate")
            .label("Trust this certificate")
            .tooltip("Trust this certificate for this host in all normal windows")
    };
    button.primary().on_click(move |_, _, cx| {
        let _ = toolbar.update(cx, |toolbar, cx| {
            if let Some(event) = toolbar.site_info.confirm(&displayed) {
                cx.emit(event);
                cx.notify();
            }
        });
    })
}

fn cancel_button(displayed: Rc<RootReview>, toolbar: WeakEntity<Toolbar>) -> Button {
    Button::new("cancel-ca-root")
        .outline()
        .label("Cancel")
        .on_click(move |_, _, cx| {
            let _ = toolbar.update(cx, |toolbar, cx| {
                if toolbar.site_info.transition(&displayed, RootReview::Idle) {
                    cx.notify();
                }
            });
        })
}

fn render_review(
    popup: Div,
    displayed: Rc<RootReview>,
    toolbar: WeakEntity<Toolbar>,
    height: Pixels,
) -> Div {
    let cancel = cancel_button(displayed.clone(), toolbar.clone());
    let popup = popup.child(
        div()
            .font_weight(FontWeight::SEMIBOLD)
            .child("Review CA root"),
    );
    match displayed.as_ref() {
        RootReview::Loading => popup.child("Waiting for a CA certificate…").child(cancel),
        RootReview::Failed(message) => popup.child(message.clone()).child(cancel),
        RootReview::Ready(root) => popup
            .child(root_details(root, height))
            .child(cancel)
            .child(trust_button(displayed.clone(), toolbar)),
        RootReview::Idle => unreachable!("idle popup shows the site certificate"),
    }
}

fn root_details(root: &Authority, height: Pixels) -> Stateful<Div> {
    div()
        .id("ca-root-details")
        .max_h(height * 0.5)
        .overflow_y_scroll()
        .child(detail_row("Subject", &root.subject))
        .child(detail_row("SHA-256 fingerprint", &root.fingerprint))
        .child(div().child(format!(
            "Trust this root only for the hostname shown above in {SCOPE}. Only valid renewals signed under this root will be accepted."
        )))
}

fn site_hostname(origin: &Origin) -> Option<String> {
    match origin {
        Origin::Tuple(_, host, _) => Some(host.to_string()),
        Origin::Opaque(_) => None,
    }
}

fn transport_message(transport: &Transport) -> &'static str {
    match transport {
        Transport::Unavailable => "Connection information is unavailable.",
        Transport::Http => "HTTP connection is not encrypted.",
        Transport::Verified(_) => "WebKit verified the main page certificate.",
        Transport::Rejected { .. } => "WebKit did not verify the site certificate.",
    }
}

fn certificate_details(connection: &SiteConnection) -> impl IntoIterator<Item = Div> {
    let cert = match connection {
        SiteConnection::Site(_, Transport::Verified(cert) | Transport::Rejected { cert, .. }) => {
            Some(cert.as_ref())
        }
        _ => None,
    };
    cert.into_iter().flat_map(certificate_rows)
}

/// The tab, URI, certificate hash and hostname for trusting a rejected
/// certificate, offered only when the engine allows trusting it.
fn rejected_trust_action(
    connection: &SiteConnection,
    tab: Option<TabId>,
) -> Option<(TabId, String, String, String)> {
    let SiteConnection::Site(
        origin,
        Transport::Rejected {
            cert,
            uri,
            trust_available: true,
            ..
        },
    ) = connection
    else {
        return None;
    };
    Some((
        tab?,
        uri.clone(),
        cert.sha256.clone()?,
        site_hostname(origin)?,
    ))
}

fn certificate_rows(cert: &Certificate) -> impl Iterator<Item = Div> {
    [
        ("Subject", cert.subject.as_deref()),
        ("Issuer", cert.issuer.as_deref()),
        ("Valid from", cert.valid_from.as_deref()),
        ("Valid until", cert.valid_until.as_deref()),
        ("SHA-256 fingerprint", cert.sha256.as_deref()),
    ]
    .into_iter()
    .filter_map(|(label, value)| Some(detail_row(label, value?)))
}

fn detail_row(label: &'static str, value: &str) -> Div {
    div()
        .child(
            div()
                .text_color(rgb(style::ADDRESS_DETAIL_FG))
                .text_size(style::scaled_px(11.))
                .child(label),
        )
        .child(div().child(value.to_owned()))
}

#[cfg(test)]
mod tests {
    use url::Url;

    use super::{
        Certificate, RootReview, SiteConnection, SiteInfo, ToolbarEvent, Transport, load_root,
        rejected_trust_action,
    };
    use std::{path::PathBuf, rc::Rc};

    const ROOT: &str = include_str!("../../../scripts/fixtures/ca-preview.pem");
    const SITE: &str = "https://self-signed.example/";

    fn open_site() -> SiteInfo {
        let mut info = SiteInfo::default();
        info.set_connection(7, rejected(SITE, Some("ab12"), true));
        info.set_open(true);
        info
    }

    fn begin_review(info: &mut SiteInfo) -> Rc<RootReview> {
        let displayed = info.review.clone();
        assert!(info.transition(&displayed, RootReview::Loading));
        info.review.clone()
    }

    fn rejected(url: &str, sha256: Option<&str>, trust_available: bool) -> SiteConnection {
        let cert = Certificate {
            subject: None,
            issuer: None,
            valid_from: None,
            valid_until: None,
            sha256: sha256.map(str::to_owned),
        };
        SiteConnection::Site(
            Url::parse(url).unwrap().origin(),
            Transport::Rejected {
                cert: Box::new(cert),
                uri: format!("{url}login"),
                trust_available,
                root_pem: None,
            },
        )
    }

    #[test]
    fn leaf_and_reviewed_root_keep_the_rejected_leaf_identity() {
        let mut info = open_site();
        let leaf = info.review.clone();
        assert!(matches!(
            info.confirm(&leaf),
            Some(ToolbarEvent::TrustRejectedCertificate { root_pem: None, .. })
        ));

        let pending = begin_review(&mut info);
        assert!(info.confirm(&pending).is_none());
        let root = load_root(Some(ROOT), || {
            panic!("presented root does not need a picker")
        });
        assert!(info.finish_review(&pending, root));
        let displayed = info.review.clone();
        assert!(
            matches!(displayed.as_ref(), RootReview::Ready(root) if root.subject == "CN=Private Seat CA")
        );
        assert!(info.confirm(&leaf).is_none());
        let Some(ToolbarEvent::TrustRejectedCertificate {
            tab,
            uri,
            sha256,
            root_pem,
        }) = info.confirm(&displayed)
        else {
            panic!("expected explicit root approval");
        };
        assert_eq!(tab, 7);
        assert_eq!(uri, "https://self-signed.example/login");
        assert_eq!(sha256, "ab12");
        assert_eq!(root_pem.unwrap().trim(), ROOT.trim());
        assert!(info.confirm(&displayed).is_none());
    }

    #[test]
    fn picker_cancel_error_and_late_results_cannot_approve_a_root() {
        let mut info = open_site();
        let canceled = begin_review(&mut info);
        assert!(info.finish_review(&canceled, load_root(None, || Ok(None))));
        assert!(matches!(info.review.as_ref(), RootReview::Idle));
        let pending = begin_review(&mut info);
        let path =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("scripts/fixtures/ca-preview.pem");
        let selected = load_root(None, || Ok(Some(path))).unwrap().unwrap();
        assert!(!info.finish_review(&canceled, Ok(Some(selected.clone()))));
        assert!(info.finish_review(&pending, Ok(Some(selected))));
        let displayed = info.review.clone();
        assert!(info.transition(&displayed, RootReview::Idle));
        assert!(info.confirm(&displayed).is_none());

        let pending = begin_review(&mut info);
        let invalid = load_root(Some("invalid"), || {
            panic!("do not substitute a different root")
        });
        assert!(info.finish_review(&pending, invalid));
        let failed = info.review.clone();
        assert!(matches!(failed.as_ref(), RootReview::Failed(_)));
        assert!(info.confirm(&failed).is_none());
    }

    #[test]
    fn dismissal_tab_and_connection_changes_invalidate_outstanding_reviews() {
        let mut info = open_site();
        let pending = begin_review(&mut info);
        info.set_open(false);
        info.set_open(true);
        assert!(!info.finish_review(&pending, Ok(None)));
        let pending = begin_review(&mut info);
        assert!(!info.set_connection(7, rejected(SITE, Some("ab12"), true)));
        assert!(info.finish_review(&pending, load_root(Some(ROOT), || unreachable!())));
        let displayed = info.review.clone();
        assert!(info.set_connection(8, rejected(SITE, Some("ab12"), true)));
        assert!(!info.open);
        info.set_open(true);
        assert!(info.confirm(&displayed).is_none());
        let pending = begin_review(&mut info);
        assert!(info.set_connection(8, rejected(SITE, Some("replacement"), true)));
        info.set_open(true);
        assert!(!info.finish_review(&pending, load_root(Some(ROOT), || unreachable!())));
        assert!(matches!(info.review.as_ref(), RootReview::Idle));
    }

    #[test]
    fn trust_is_offered_only_for_a_trustable_rejected_certificate_in_a_tab() {
        let site = "https://self-signed.example/";
        assert_eq!(
            rejected_trust_action(&rejected(site, Some("ab12"), true), Some(7)),
            Some((
                7,
                "https://self-signed.example/login".into(),
                "ab12".into(),
                "self-signed.example".into()
            ))
        );
        for (connection, tab) in [
            (rejected(site, Some("ab12"), true), None),
            (rejected(site, Some("ab12"), false), Some(7)),
            (rejected(site, None, true), Some(7)),
            (rejected("data:text/plain,", Some("ab12"), true), Some(7)),
            (SiteConnection::Internal, Some(7)),
        ] {
            assert_eq!(rejected_trust_action(&connection, tab), None);
        }
    }
}
