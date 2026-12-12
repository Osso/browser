use gpui_kit::base::Popover;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use url::Origin;

use super::{Toolbar, style, toolbar_icon};
use crate::engine::{
    TabId,
    site_connection::{Certificate, SiteConnection, Transport},
};

const LOCK_ICON: &[u8] = include_bytes!("../../../assets/icons/toolbar-lock.svg");
const SHIELD_ICON: &[u8] = include_bytes!("../../../assets/icons/toolbar-shield.svg");
const POPUP_WIDTH: f32 = 336.;
const LABEL: &str = "Site information";

impl Toolbar {
    pub(super) fn render_site_info(&self, cx: &mut Context<Self>) -> Popover {
        let icon = match self.site_connection {
            SiteConnection::Site(_, Transport::Verified(_)) => LOCK_ICON,
            _ => SHIELD_ICON,
        };
        let toolbar = cx.weak_entity();
        let site_info_toolbar = toolbar.clone();
        let connection = self.site_connection.clone();
        let tab = self.site_info_tab;
        Popover::new("site-information")
            .flex_none()
            .offset(style::scaled_px(5.))
            .open(self.site_info_open)
            .on_open_change(move |&open, _, cx| {
                let _ = toolbar.update(cx, |toolbar, cx| {
                    toolbar.site_info_open = open;
                    cx.notify();
                });
            })
            .trigger_with(move |open, _, _| site_info_button(icon, open).into_any_element())
            .content(move |_, window, _| {
                render_connection(
                    &connection,
                    window.viewport_size().width,
                    tab,
                    site_info_toolbar.clone(),
                )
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

fn render_connection(
    connection: &SiteConnection,
    viewport_width: Pixels,
    tab: Option<TabId>,
    toolbar: WeakEntity<Toolbar>,
) -> Div {
    let w = style::scaled_px(POPUP_WIDTH).min(viewport_width);
    let (status, site) = match connection {
        SiteConnection::Unavailable => ("Connection information is unavailable.", None),
        SiteConnection::Internal => ("This page does not use a site connection.", None),
        SiteConnection::Site(origin, transport) => (transport_message(transport), Some(origin)),
    };
    let trust_action = rejected_trust_action(connection, tab);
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
        .child(div().font_weight(FontWeight::SEMIBOLD).child(LABEL))
        .when_some(site.and_then(site_hostname), |popup, hostname| {
            popup.child(detail_row("Hostname", &hostname))
        })
        .child(div().child(status))
        .children(certificate_details(connection))
        .when_some(
            trust_action,
            |popup, (tab, uri, sha256, hostname)| {
                let scope = if cfg!(feature="containers") { "normal windows and containers" } else { "normal windows" };
                popup
                    .child(
                        Button::new("trust-rejected-certificate")
                            .primary()
                            .label("Trust this certificate")
                            .tooltip("Trust this certificate for this host in all normal windows")
                            .on_click(move |_, _, cx| {
                                let _ = toolbar.update(cx, |_, cx| {
                                    cx.emit(super::ToolbarEvent::TrustRejectedCertificate {
                                        tab,
                                        uri: uri.clone(),
                                        sha256: sha256.clone(),
                                    });
                                });
                            }),
                    )
                    .child(
                        div()
                            .text_color(rgb(style::ADDRESS_DETAIL_FG))
                            .text_size(style::scaled_px(12.))
                            .child(format!(
                                "Trusts only this certificate for {hostname} across {scope}. Saved until removed in about:certificates."
                            )),
                    )
            },
        )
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

    use super::{Certificate, SiteConnection, Transport, rejected_trust_action};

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
            },
        )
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
