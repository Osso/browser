use gpui_kit::base::Popover;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_widgets::{Button, Metal as _, Palette};
use url::Origin;

use super::{Toolbar, ToolbarEvent, style, toolbar_icon};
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

#[derive(Clone, Default)]
pub(super) struct SiteInfo {
    connection: SiteConnection,
    tab: Option<TabId>,
    open: bool,
}

impl SiteInfo {
    pub(super) fn set_connection(&mut self, tab: TabId, connection: SiteConnection) -> bool {
        if self.tab == Some(tab) && self.connection == connection {
            return false;
        }
        self.open = false;
        self.tab = Some(tab);
        self.connection = connection;
        true
    }

    fn confirm(&self) -> Option<ToolbarEvent> {
        let (tab, uri, sha256, _) = rejected_trust_action(&self.connection, self.tab)?;
        Some(ToolbarEvent::TrustRejectedCertificate { tab, uri, sha256 })
    }
}

impl Toolbar {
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
                    toolbar.site_info.open = open;
                    cx.notify();
                });
            })
            .trigger_with(move |open, _, _| site_info_button(icon, open).into_any_element())
            .content(move |_, window, cx| {
                render_connection(&info, window.viewport_size(), site_info_toolbar, cx)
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
        // The popover opens on mouse-down. A click handler makes the button offer a press to
        // accessibility clients; that press arrives as a mouse click.
        .on_click(|_, _, _| {})
        .child(toolbar_icon(
            icon,
            style::ADDRESS_ICON,
            rgb(style::SECURITY_ICON_FG),
        ))
}

fn popup_frame(viewport: Size<Pixels>, cx: &App) -> Div {
    let w = style::scaled_px(POPUP_WIDTH).min(viewport.width);
    div()
        .w(w)
        .rounded(style::scaled_px(9.))
        .plate(&Palette::of(cx))
        .text_color(style::toolbar_fg())
        .text_size(style::scaled_px(13.))
        .p(style::scaled_px(12.))
        .flex()
        .flex_col()
        .gap(style::scaled_px(5.))
}

fn render_connection(
    info: &SiteInfo,
    viewport: Size<Pixels>,
    toolbar: WeakEntity<Toolbar>,
    cx: &App,
) -> Div {
    let (status, site) = match &info.connection {
        SiteConnection::Unavailable => ("Connection information is unavailable.", None),
        SiteConnection::Internal => ("This page does not use a site connection.", None),
        SiteConnection::Site(origin, transport) => (transport_message(transport), Some(origin)),
    };
    let popup = popup_frame(viewport, cx)
        .child(div().font_weight(FontWeight::SEMIBOLD).child(LABEL))
        .when_some(site.and_then(site_hostname), |popup, hostname| {
            popup.child(detail_row("Hostname", &hostname))
        });
    popup
        .child(div().child(status))
        .children(certificate_details(&info.connection))
        .when_some(
            rejected_trust_action(&info.connection, info.tab),
            |popup, (_, _, _, hostname)| render_trust_action(popup, hostname, toolbar),
        )
}

fn render_trust_action(popup: Div, hostname: String, toolbar: WeakEntity<Toolbar>) -> Div {
    let trust = Button::new("trust-rejected-certificate")
        .primary()
        .label("Trust this certificate")
        .on_click(move |_, _, cx| {
            let _ = toolbar.update(cx, |toolbar, cx| {
                if let Some(event) = toolbar.site_info.confirm() {
                    cx.emit(event);
                }
            });
        });
    popup.child(trust).child(
        div()
            .text_color(rgb(style::ADDRESS_DETAIL_FG))
            .text_size(style::scaled_px(12.))
            .child(format!(
                "Trusts this certificate for {hostname} across {SCOPE}. Renewals from the same issuer keep working. Saved until removed in about:certificates."
            )),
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
        Certificate, SiteConnection, SiteInfo, ToolbarEvent, Transport, rejected_trust_action,
    };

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
    fn trust_names_the_rejected_tab_uri_and_certificate() {
        let mut info = SiteInfo::default();
        info.set_connection(
            7,
            rejected("https://self-signed.example/", Some("ab12"), true),
        );
        let Some(ToolbarEvent::TrustRejectedCertificate { tab, uri, sha256 }) = info.confirm()
        else {
            panic!("expected a trust request");
        };
        assert_eq!(tab, 7);
        assert_eq!(uri, "https://self-signed.example/login");
        assert_eq!(sha256, "ab12");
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
