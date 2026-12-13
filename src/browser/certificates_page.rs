//! Browser-owned view of saved site certificate exceptions and browser-only CA roots.

use gpui_kit::base::Disableable as _;
use gpui_kit::component::button::Button;
use gpui_kit::component::{Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::style::{self, scaled_px};
use crate::ca_store;
use crate::engine::certificate_exceptions::{Approval, list, remove};

const RESTART_NOTICE: &str = "Running browser sessions may still trust a removed certificate until you restart the browser. Removal does not restart the browser.";

enum StoreState {
    Ready,
    Loading,
    Removing,
    Error(String),
}

impl StoreState {
    fn busy(&self) -> bool {
        matches!(self, Self::Loading | Self::Removing)
    }

    fn message(&self) -> Option<&str> {
        match self {
            Self::Ready => None,
            Self::Loading => Some("Loading saved certificate exceptions…"),
            Self::Removing => Some("Removing saved certificate exception…"),
            Self::Error(error) => Some(error),
        }
    }
}

pub(super) struct CertificatesPage {
    approvals: Vec<Approval>,
    roots: anyhow::Result<Vec<ca_store::Authority>>,
    confirming: Option<String>,
    state: StoreState,
}

impl CertificatesPage {
    pub(super) fn new(_: &mut Context<Self>) -> Self {
        Self {
            approvals: Vec::new(),
            roots: Ok(Vec::new()),
            confirming: None,
            state: StoreState::Ready,
        }
    }

    pub(super) fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.state.busy() {
            return;
        }
        self.approvals.clear();
        self.confirming = None;
        self.state = StoreState::Loading;
        cx.notify();
        let task = cx
            .background_executor()
            .spawn(async { (list(), ca_store::list()) });
        cx.spawn(async move |page, cx| {
            let (approvals, roots) = task.await;
            let _ = page.update(cx, |page, cx| {
                page.roots = roots;
                page.state = match approvals {
                    Ok(approvals) => {
                        page.approvals = approvals;
                        StoreState::Ready
                    }
                    Err(error) => StoreState::Error(format!(
                        "Cannot load saved certificate exceptions: {error:#}"
                    )),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn request_removal(&mut self, id: &str, cx: &mut Context<Self>) {
        let exists = self.approvals.iter().any(|approval| approval.id == id);
        if self.state.busy() || !exists {
            return;
        }
        self.confirming = Some(id.to_owned());
        cx.notify();
    }

    fn cancel_removal(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.confirming.as_deref() == Some(id) {
            self.confirming = None;
            cx.notify();
        }
    }

    fn confirm_removal(&mut self, id: String, cx: &mut Context<Self>) {
        if self.state.busy() || self.confirming.as_deref() != Some(id.as_str()) {
            return;
        }
        self.confirming = None;
        self.state = StoreState::Removing;
        cx.notify();
        let task = cx
            .background_executor()
            .spawn(async move { remove(&id).map(|_| id) });
        cx.spawn(async move |page, cx| {
            let result = task.await;
            let _ = page.update(cx, |page, cx| {
                page.state = match result {
                    Ok(id) => {
                        page.approvals.retain(|approval| approval.id != id);
                        StoreState::Ready
                    }
                    Err(error) => StoreState::Error(format!(
                        "Cannot remove saved certificate exception: {error:#}"
                    )),
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn render_approval(
        &self,
        approval: &Approval,
        now_unix: i64,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let confirming = self.confirming.as_deref() == Some(approval.id.as_str());
        let issuer = approval.issuer.as_deref().unwrap_or("Unavailable");
        let scope = if approval.is_root {
            "Host CA root"
        } else {
            "Site certificate"
        };
        certificate_row()
            .id(format!("certificate-approval-row-{}", approval.id))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(format!("{} — {scope}", approval.host)),
            )
            .child(format!("Issuer: {issuer}"))
            .child(format!("Valid until: {}", approval.expiry_text(now_unix)))
            .child(render_fingerprint(&approval.fingerprint))
            .child(if confirming {
                self.render_confirmation(approval, cx)
            } else {
                self.render_remove_button(approval, cx)
            })
    }

    fn render_remove_button(&self, approval: &Approval, cx: &mut Context<Self>) -> Div {
        let id = approval.id.clone();
        h_flex().child(
            Button::new(format!("certificate-approval-remove-{id}"))
                .label("Remove")
                .small()
                .disabled(self.state.busy())
                .on_click(cx.listener(move |page, _, _, cx| page.request_removal(&id, cx))),
        )
    }

    fn render_confirmation(&self, approval: &Approval, cx: &mut Context<Self>) -> Div {
        let confirm_id = approval.id.clone();
        let cancel_id = approval.id.clone();
        let busy = self.state.busy();
        v_flex().gap_2().child("Remove this saved approval?").child(
            h_flex()
                .gap_2()
                .flex_wrap()
                .child(
                    Button::new(format!("certificate-approval-confirm-{confirm_id}"))
                        .label("Confirm remove")
                        .small()
                        .disabled(busy)
                        .on_click(cx.listener(move |page, _, _, cx| {
                            page.confirm_removal(confirm_id.clone(), cx)
                        })),
                )
                .child(
                    Button::new(format!("certificate-approval-cancel-{cancel_id}"))
                        .label("Cancel")
                        .small()
                        .disabled(busy)
                        .on_click(
                            cx.listener(move |page, _, _, cx| page.cancel_removal(&cancel_id, cx)),
                        ),
                ),
        )
    }

    fn status_message(&self) -> Option<&str> {
        self.state.message().or_else(|| {
            self.approvals
                .is_empty()
                .then_some("No saved site certificate exceptions.")
        })
    }

    fn render_header(&self, cx: &mut Context<Self>) -> Div {
        v_flex()
            .gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).text_lg().child("Certificates"))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Site certificate approvals"))
            .child("Site certificates cover one certificate. Host CA roots also cover valid renewals for the exact hostname.")
            .child("Saved site certificate exceptions apply only to normal browsing, not to private or automation sessions.")
            .child(RESTART_NOTICE)
            .child(h_flex().child(
                Button::new("certificate-approvals-refresh")
                    .label("Refresh")
                    .small()
                    .disabled(self.state.busy())
                    .on_click(cx.listener(|page, _, _, cx| page.refresh(cx))),
            ))
    }

    fn render_roots(&self) -> Div {
        let section = v_flex()
            .flex_shrink_0()
            .gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Browser-only CA roots"))
            .child("These roots can validate certificates for any site in this browser. They do not change system trust.")
            .child("Manage roots in about:config. Changes take effect after a full browser restart.");
        match &self.roots {
            Err(error) => section.child(format!("Cannot load browser-only CA roots: {error:#}")),
            Ok(roots) if roots.is_empty() => section.child("No saved browser-only CA roots."),
            Ok(roots) => section.children(roots.iter().map(|root| {
                certificate_row()
                    .child(format!("Subject: {}", root.subject))
                    .child(render_fingerprint(&root.fingerprint))
            })),
        }
    }
}

fn certificate_row() -> Div {
    v_flex()
        .flex_shrink_0()
        .gap_2()
        .py_3()
        .border_b_1()
        .border_color(style::indent_line())
}

fn render_fingerprint(fingerprint: &str) -> Div {
    div()
        .font_family("monospace")
        .whitespace_normal()
        .child(format!("SHA-256: {fingerprint}"))
}

impl Render for CertificatesPage {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let now_unix = chrono::Utc::now().timestamp();
        v_flex()
            .id("certificates-page")
            .size_full()
            .min_w_0()
            .p_4()
            .gap_4()
            .bg(style::frame_bg())
            .text_color(style::toolbar_fg())
            .text_size(scaled_px(14.))
            .overflow_y_scroll()
            .child(self.render_header(cx).flex_shrink_0())
            .when_some(self.status_message(), |page, message| {
                page.child(div().flex_shrink_0().child(message.to_owned()))
            })
            .children(
                self.approvals
                    .iter()
                    .map(|approval| self.render_approval(approval, now_unix, cx)),
            )
            .when(!matches!(self.state, StoreState::Loading), |page| {
                page.child(self.render_roots())
            })
    }
}
