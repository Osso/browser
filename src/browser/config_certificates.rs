//! Browser-only CA roots in about:config.

use std::path::PathBuf;
use std::process::Command;

use gpui_kit::base::Disableable as _;
#[cfg(feature = "panels")]
use gpui_kit::component::input::Textarea;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{ConfigPage, style};
use crate::ca_store::Authority;
#[cfg(feature = "panels")]
use crate::shared_tab::pin::Pin;

const CERTIFICATE_SCOPE: &str = "This CA can validate TLS certificates for any site opened in this browser. It will not change system trust. Restart the browser to apply it.";

#[derive(Default)]
pub(super) struct Certificates {
    authorities: Vec<Authority>,
    selected: Option<Authority>,
    confirming_remove: Option<String>,
    busy: bool,
    status: String,
    #[cfg(feature = "panels")]
    pinned: Option<Pin>,
    #[cfg(feature = "panels")]
    review: Option<Pin>,
    #[cfg(feature = "panels")]
    pin_error: String,
}

impl ConfigPage {
    pub(super) fn refresh_certificates(&mut self, cx: &mut Context<Self>) {
        #[cfg(feature = "panels")]
        self.load_pin();
        self.certificates.busy = true;
        self.certificates.status.clear();
        let task = cx.background_executor().spawn(async {
            crate::ca_store::list().map_err(|error| format!("List browser CAs: {error:#}"))
        });
        cx.spawn(async move |page, cx| {
            let result = task.await;
            let _ = page.update(cx, |page, cx| {
                page.certificates.busy = false;
                match result {
                    Ok(authorities) => page.certificates.authorities = authorities,
                    Err(error) => page.certificates.status = error,
                }
                cx.notify();
            });
        })
        .detach();
    }

    #[cfg(feature = "panels")]
    fn load_pin(&mut self) {
        self.certificates.review = None;
        self.certificates.pin_error.clear();
        self.certificates.pinned = match Pin::load() {
            Ok(pin) => pin,
            Err(error) => {
                self.certificates.pin_error = error;
                None
            }
        };
    }

    #[cfg(feature = "panels")]
    fn review_pin(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.load_pin();
        if self.certificates.pin_error.is_empty() {
            match Pin::parse(&self.pin_text.read(cx).value()) {
                Ok(pin) => self.certificates.review = Some(pin),
                Err(_) => {
                    self.certificates.pin_error =
                        "Invalid key or fingerprint. Paste both lines from Pi.".into()
                }
            }
        }
        self.pin_text
            .update(cx, |input, cx| input.set_value(String::new(), window, cx));
        cx.notify();
    }

    #[cfg(feature = "panels")]
    fn confirm_pin(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(pin) = self.certificates.review.take() else {
            return;
        };
        match pin.save() {
            Ok(()) => self.certificates.pinned = Some(pin),
            Err(error) => self.certificates.pin_error = error,
        }
        cx.notify();
    }

    fn choose_certificate(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        self.certificates.busy = true;
        self.certificates.status.clear();
        self.certificates.selected = None;
        let task = cx.background_executor().spawn(async {
            let path = choose_certificate_file()?;
            let Some(path) = path else {
                return Ok(None);
            };
            crate::ca_store::inspect(&path)
                .map(Some)
                .map_err(|error| format!("Inspect certificate {}: {error:#}", path.display()))
        });
        cx.spawn(async move |page, cx| {
            let result = task.await;
            let _ = page.update(cx, |page, cx| {
                page.certificates.busy = false;
                match result {
                    Ok(Some(authority)) => page.certificates.selected = Some(authority),
                    Ok(None) => {}
                    Err(error) => page.certificates.status = error,
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn import_certificate(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(authority) = self.certificates.selected.clone() else {
            return;
        };
        self.certificates.busy = true;
        self.certificates.status.clear();
        let task = cx.background_executor().spawn(async move {
            crate::ca_store::import(&authority)
                .and_then(|()| crate::ca_store::list())
                .map(|authorities| (authority, authorities))
                .map_err(|error| format!("Import browser CA: {error:#}"))
        });
        cx.spawn(async move |page, cx| {
            let result = task.await;
            let _ = page.update(cx, |page, cx| {
                page.certificates.busy = false;
                match result {
                    Ok((authority, authorities)) => {
                        page.certificates.authorities = authorities;
                        page.certificates.selected = None;
                        page.certificates.status = format!(
                            "Imported {} (SHA-256 {}). Restart the browser to apply this change.",
                            authority.subject, authority.fingerprint
                        );
                    }
                    Err(error) => page.certificates.status = error,
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn remove_certificate(&mut self, fingerprint: String, cx: &mut Context<Self>) {
        if self.certificates.confirming_remove.as_deref() != Some(&fingerprint) {
            self.certificates.confirming_remove = Some(fingerprint);
            cx.notify();
            return;
        }
        self.certificates.busy = true;
        self.certificates.status.clear();
        self.certificates.confirming_remove = None;
        let task = cx.background_executor().spawn(async move {
            crate::ca_store::remove(&fingerprint)
                .and_then(|()| crate::ca_store::list())
                .map(|authorities| (fingerprint, authorities))
                .map_err(|error| format!("Remove browser CA: {error:#}"))
        });
        cx.spawn(async move |page, cx| {
            let result = task.await;
            let _ = page.update(cx, |page, cx| {
                page.certificates.busy = false;
                match result {
                    Ok((fingerprint, authorities)) => {
                        page.certificates.authorities = authorities;
                        page.certificates.status = format!(
                            "Removed browser CA (SHA-256 {fingerprint}). Restart the browser to apply this change."
                        );
                    }
                    Err(error) => page.certificates.status = error,
                }
                cx.notify();
            });
        })
        .detach();
    }

    #[cfg(feature = "panels")]
    pub(super) fn render_certificates(&self, cx: &mut Context<Self>) -> Div {
        let page = self.render_pin_section(cx);
        page.child(self.render_ca_section(cx))
    }

    #[cfg(not(feature = "panels"))]
    pub(super) fn render_certificates(&self, cx: &mut Context<Self>) -> Div {
        self.render_ca_section(cx)
    }

    #[cfg(feature = "panels")]
    fn render_pin_section(&self, cx: &mut Context<Self>) -> Div {
        let mut section = v_flex()
            .gap_2()
            .child(utility_heading("Pi server key"))
            .child("Pi decides which sessions can use this browser. Every browser-cli command needs a signature from this server.");
        if let Some(pin) = &self.certificates.pinned {
            section = section.child(format!(
                "Trusted server: {}   {}",
                pin.host, pin.fingerprint
            ));
        }
        if let Some(pin) = &self.certificates.review {
            return section.child(render_pin_review(
                pin,
                self.certificates.pinned.is_some(),
                cx,
            ));
        }
        section
            .child("Run `pi server key fingerprint` on the signing host. Paste both lines here.")
            .child(
                Textarea::new(&self.pin_text)
                    .aria_label("Pi server fingerprint and public key")
                    .h(style::scaled_px(72.))
                    .bg(style::address_bg()),
            )
            .child(utility_button("Review Pi server key").on_click(cx.listener(Self::review_pin)))
            .child(self.certificates.pin_error.clone())
    }

    fn render_ca_section(&self, cx: &mut Context<Self>) -> Div {
        let mut page = v_flex()
            .gap_3()
            .child(utility_button("Manage site certificate approvals").on_click(cx.listener(|_, _, _, cx| {
                cx.emit(super::ConfigEvent::OpenCertificateApprovals);
            })))
            .child(utility_heading("Browser-only CA roots"))
            .child(CERTIFICATE_SCOPE)
            .child("Changes do not affect the running browser. Import or removal takes effect after a full restart.")
            .child(
                utility_button("Choose CA certificate…")
                    .disabled(self.certificates.busy)
                    .on_click(cx.listener(Self::choose_certificate)),
            );

        if let Some(authority) = &self.certificates.selected {
            page = page.child(render_import_confirmation(
                authority,
                self.certificates.busy,
                cx,
            ));
        }
        if self.certificates.authorities.is_empty() && !self.certificates.busy {
            page = page.child("No browser-only CA roots are installed.");
        }
        for authority in &self.certificates.authorities {
            page = page.child(render_authority(authority, self, cx));
        }
        page.child(
            div()
                .text_color(style::frame_fg())
                .child(self.certificates.status.clone()),
        )
    }
}

#[cfg(feature = "panels")]
fn render_pin_review(pin: &Pin, replace: bool, cx: &mut Context<ConfigPage>) -> Div {
    v_flex()
        .gap_2()
        .p_3()
        .border_1()
        .border_color(style::indent_line())
        .child(format!("Signing host: {}", pin.host))
        .child(
            div()
                .font_family("monospace")
                .child(pin.fingerprint.clone()),
        )
        .child("Compare this fingerprint with the first line from Pi. Confirm only if they match.")
        .child(
            h_flex()
                .gap_2()
                .child(
                    utility_button(if replace {
                        "Replace trusted Pi server"
                    } else {
                        "Trust this Pi server"
                    })
                    .on_click(cx.listener(ConfigPage::confirm_pin)),
                )
                .child(
                    utility_button("Cancel").on_click(cx.listener(|page, _, _, cx| {
                        page.certificates.review = None;
                        cx.notify();
                    })),
                ),
        )
}

fn render_import_confirmation(
    authority: &Authority,
    busy: bool,
    cx: &mut Context<ConfigPage>,
) -> Div {
    v_flex()
        .gap_2()
        .p_3()
        .border_1()
        .border_color(style::indent_line())
        .child(utility_heading("Review certificate before import"))
        .child(format!("Subject: {}", authority.subject))
        .child(
            div()
                .font_family("monospace")
                .child(format!("SHA-256: {}", authority.fingerprint)),
        )
        .child(CERTIFICATE_SCOPE)
        .child(
            h_flex()
                .gap_2()
                .child(
                    utility_button("Trust this CA in this browser")
                        .disabled(busy)
                        .on_click(cx.listener(ConfigPage::import_certificate)),
                )
                .child(
                    utility_button("Cancel")
                        .disabled(busy)
                        .on_click(cx.listener(|page, _, _, cx| {
                            page.certificates.selected = None;
                            cx.notify();
                        })),
                ),
        )
}

fn render_authority(authority: &Authority, page: &ConfigPage, cx: &mut Context<ConfigPage>) -> Div {
    let fingerprint = authority.fingerprint.clone();
    let confirming = page.certificates.confirming_remove.as_deref() == Some(&fingerprint);
    let action = if confirming {
        "Confirm remove"
    } else {
        "Remove"
    };
    v_flex()
        .gap_2()
        .py_2()
        .border_b_1()
        .border_color(style::indent_line())
        .child(authority.subject.clone())
        .child(
            div()
                .font_family("monospace")
                .child(format!("SHA-256: {}", authority.fingerprint)),
        )
        .child(
            h_flex()
                .gap_2()
                .child(
                    utility_button(action)
                        .disabled(page.certificates.busy)
                        .on_click(cx.listener(move |page, _, _, cx| {
                            page.remove_certificate(fingerprint.clone(), cx)
                        })),
                )
                .when(confirming, |row| {
                    row.child(
                        utility_button("Cancel").on_click(cx.listener(|page, _, _, cx| {
                            page.certificates.confirming_remove = None;
                            cx.notify();
                        })),
                    )
                }),
        )
}

pub(in crate::browser) fn choose_certificate_file() -> Result<Option<PathBuf>, String> {
    let output = Command::new("/usr/bin/zenity")
        .args([
            "--file-selection",
            "--title=Choose a CA certificate",
            "--file-filter=Certificates | *.pem *.crt *.cer",
        ])
        .output()
        .map_err(|error| format!("Open certificate file picker: {error}"))?;
    if output.status.success() {
        let path = String::from_utf8(output.stdout)
            .map_err(|error| format!("Read certificate file picker result: {error}"))?;
        let path = path.trim_end_matches(['\r', '\n']);
        return Ok(Some(PathBuf::from(path)));
    }
    if output.status.code() == Some(1) {
        return Ok(None);
    }
    Err(format!(
        "Certificate file picker exited with status {}",
        output.status
    ))
}

fn utility_button(label: &'static str) -> gpui_kit::component::button::Button {
    gpui_kit::component::button::Button::new(label)
        .label(label)
        .small()
}

fn utility_heading(label: &'static str) -> Div {
    div()
        .font_weight(FontWeight::SEMIBOLD)
        .text_lg()
        .child(label)
}
