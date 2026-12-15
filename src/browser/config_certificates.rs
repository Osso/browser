//! Browser-only CA roots in about:config.

use std::path::PathBuf;
use std::process::Command;

use gpui_kit::base::Disableable as _;
use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{ConfigPage, style};
use crate::ca_store::Authority;
#[cfg(feature = "panels")]
use crate::shared_tab::upload::pin::Pin;

const CERTIFICATE_SCOPE: &str = "This CA can validate TLS certificates for any site opened in this browser. It will not change system trust. Restart the browser to apply it.";

const PIN_HELP: &str = "Run `pi server key fingerprint` on that host, then paste both lines here. Compare the fingerprint with line 1 before you confirm.";
const PIN_SCOPE: &str = "Browser trusts this one Pi server key for file-picker approvals. Pinning does not approve any session.";

#[derive(Default)]
pub(super) struct Certificates {
    authorities: Vec<Authority>,
    selected: Option<Authority>,
    confirming_remove: Option<String>,
    busy: bool,
    status: String,
    #[cfg(feature = "panels")]
    pin_input: Option<Entity<TextareaState>>,
    #[cfg(feature = "panels")]
    pinned: Option<String>,
    #[cfg(feature = "panels")]
    pin_review: Option<PinReview>,
    #[cfg(feature = "panels")]
    pin_error: String,
    #[cfg(feature = "panels")]
    pin_status: String,
}

#[cfg(feature = "panels")]
pub(super) struct PinReview {
    host: String,
    fingerprint: String,
    paste: String,
}

#[cfg(feature = "panels")]
impl Certificates {
    pub(super) fn new(pin_input: Entity<TextareaState>) -> Self {
        Self {
            pin_input: Some(pin_input),
            ..Self::default()
        }
    }

    pub(super) fn invalidate_pin_review(&mut self) -> bool {
        let had_review = self.pin_review.take().is_some();
        if had_review {
            self.pin_error.clear();
        }
        had_review || !self.pin_error.is_empty()
    }
}

#[cfg(not(feature = "panels"))]
impl Certificates {
    pub(super) fn new(_pin_input: Entity<TextareaState>) -> Self {
        Self::default()
    }

    pub(super) fn invalidate_pin_review(&mut self) -> bool {
        false
    }
}

#[cfg(feature = "panels")]
fn pin_loaded_line(pin: &Pin) -> String {
    format!("Pinned Pi server: {} ({})", pin.host, pin.fingerprint)
}

#[cfg(feature = "panels")]
fn pin_review_title(pinned: Option<&str>) -> &'static str {
    match pinned {
        Some(_) => "Review replacement Pi server key",
        None => "Review Pi server key",
    }
}

#[cfg(feature = "panels")]
fn pin_success_status(pin: &Pin) -> String {
    format!("Pinned Pi server {} ({}).", pin.host, pin.fingerprint)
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
        match Pin::load() {
            Ok(Some(pin)) => {
                self.certificates.pinned = Some(pin.fingerprint.clone());
                self.certificates.pin_status = pin_loaded_line(&pin);
            }
            Ok(None) => {
                self.certificates.pinned = None;
                self.certificates.pin_status.clear();
            }
            Err(error) => {
                let fingerprint = self.certificates.pinned.take();
                self.certificates.pin_review = None;
                self.certificates.pin_error = error;
                self.certificates.pin_status = match fingerprint {
                    Some(fingerprint) => format!("Current pin: {fingerprint}"),
                    None => String::new(),
                };
            }
        }
    }

    #[cfg(feature = "panels")]
    fn review_pin(&mut self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>) {
        let input = match &self.certificates.pin_input {
            Some(input) => input.read(cx).value().to_string(),
            None => String::new(),
        };
        self.certificates.pin_review = None;
        self.certificates.pin_error.clear();
        match Pin::parse(&input) {
            Ok(pin) => {
                self.certificates.pin_status.clear();
                self.certificates.pin_review = Some(PinReview {
                    host: pin.host.clone(),
                    fingerprint: pin.fingerprint.clone(),
                    paste: input,
                });
            }
            Err(error) => self.certificates.pin_error = error,
        }
        cx.notify();
    }

    #[cfg(feature = "panels")]
    fn confirm_pin(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(review) = self.certificates.pin_review.as_ref() else {
            return;
        };
        let paste = review.paste.clone();
        let previous = self.certificates.pinned.clone();
        match Pin::parse(&paste).and_then(|pin| pin.save().map(|()| pin)) {
            Ok(pin) => {
                let status = pin_success_status(&pin);
                self.certificates.pinned = Some(pin.fingerprint.clone());
                self.certificates.pin_review = None;
                self.certificates.pin_error.clear();
                self.certificates.pin_status = status;
                self.clear_pin_input(window, cx);
            }
            Err(error) => {
                self.certificates.pin_review = None;
                self.certificates.pin_error = error;
                self.certificates.pin_status = previous.unwrap_or_default();
                self.clear_pin_input(window, cx);
            }
        }
        cx.notify();
    }

    #[cfg(feature = "panels")]
    fn cancel_pin_review(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.certificates.pin_review = None;
        self.clear_pin_input(window, cx);
        cx.notify();
    }

    #[cfg(feature = "panels")]
    fn clear_pin_input(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(input) = &self.certificates.pin_input {
            input.update(cx, |state, cx| state.set_value(String::new(), window, cx));
        }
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
            .child(PIN_HELP)
            .child(PIN_SCOPE);
        if let Some(pinned) = &self.certificates.pinned {
            section = section.child(
                div()
                    .font_family("monospace")
                    .text_color(style::dim_fg())
                    .child(format!("Current pin: {pinned}")),
            );
        }
        if let Some(input) = &self.certificates.pin_input {
            section = section
                .child("Paste both lines from `pi server key fingerprint`:")
                .child(
                    Textarea::new(input)
                        .aria_label("Pi server key fingerprint")
                        .h(style::scaled_px(56.))
                        .bg(style::address_bg()),
                );
        }
        section = section.child(
            utility_button("Review Pi server key")
                .disabled(self.certificates.busy)
                .on_click(cx.listener(Self::review_pin)),
        );
        if let Some(review) = &self.certificates.pin_review {
            section = section.child(render_pin_review(review, self, cx));
        }
        if !self.certificates.pin_error.is_empty() {
            section = section.child(
                div()
                    .text_color(style::frame_fg())
                    .child(self.certificates.pin_error.clone()),
            );
        }
        if !self.certificates.pin_status.is_empty() {
            section = section.child(
                div()
                    .text_color(style::frame_fg())
                    .child(self.certificates.pin_status.clone()),
            );
        }
        section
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
fn render_pin_review(review: &PinReview, page: &ConfigPage, cx: &mut Context<ConfigPage>) -> Div {
    let mut panel = v_flex()
        .gap_2()
        .p_3()
        .border_1()
        .border_color(style::indent_line())
        .child(utility_heading(pin_review_title(
            page.certificates.pinned.as_deref(),
        )))
        .child(format!("Host: {}", review.host))
        .child(
            div()
                .font_family("monospace")
                .child(review.fingerprint.clone()),
        )
        .child("Compare this fingerprint with line 1 from `pi server key fingerprint`.");
    if let Some(previous) = &page.certificates.pinned
        && previous != &review.fingerprint
    {
        panel = panel
            .child("Replacing the current pin. Previous fingerprint:")
            .child(div().font_family("monospace").child(previous.clone()));
    }
    panel.child(
        h_flex()
            .gap_2()
            .child(
                utility_button("Pin this Pi server")
                    .disabled(page.certificates.busy)
                    .on_click(cx.listener(ConfigPage::confirm_pin)),
            )
            .child(
                utility_button("Cancel")
                    .disabled(page.certificates.busy)
                    .on_click(cx.listener(ConfigPage::cancel_pin_review)),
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

#[cfg(test)]
#[cfg(feature = "panels")]
mod tests {
    use super::*;

    #[test]
    fn pin_text_helpers_keep_the_full_fingerprint_and_name_rotation() {
        let pin = Pin {
            host: "aso".into(),
            fingerprint: "SHA256:abc".into(),
            key: [0; 32],
        };
        assert_eq!(pin_loaded_line(&pin), "Pinned Pi server: aso (SHA256:abc)");
        assert_eq!(
            pin_success_status(&pin),
            "Pinned Pi server aso (SHA256:abc)."
        );
        assert_eq!(pin_review_title(None), "Review Pi server key");
        assert_eq!(
            pin_review_title(Some("SHA256:old")),
            "Review replacement Pi server key"
        );
    }

    #[test]
    fn editing_the_paste_invalidates_a_stale_review() {
        let mut certificates = Certificates::default();
        assert!(!certificates.invalidate_pin_review());
        certificates.pin_review = Some(PinReview {
            host: "aso".into(),
            fingerprint: "SHA256:new".into(),
            paste: String::new(),
        });
        certificates.pin_error = "invalid pin".into();
        assert!(certificates.invalidate_pin_review());
        assert!(certificates.pin_review.is_none());
        assert!(certificates.pin_error.is_empty());
        assert!(!certificates.invalidate_pin_review());
    }
}
