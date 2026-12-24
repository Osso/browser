//! The bar above a page that asks for the microphone or the camera.

use gpui_kit::component::h_flex;
use gpui_kit::*;
use gpui_widgets::{Button, Metal as _, Palette};

use super::{Browser, style};
use crate::engine::TabId;
use crate::engine::media_permission::{Devices, Request};

impl Browser {
    /// The request waits in its tab until the user answers it there.
    pub(super) fn ask_media_permission(
        &mut self,
        tab: TabId,
        request: Request,
        cx: &mut Context<Self>,
    ) {
        self.update_tab(tab, |state| state.media_permission = Some(request));
        cx.notify();
    }

    fn answer_media_permission(&mut self, tab: TabId, allow: bool, cx: &mut Context<Self>) {
        let request = self
            .tabs
            .get_mut(&tab)
            .and_then(|state| state.media_permission.take());
        if let Some(request) = request {
            // The page may be gone already.
            let _ = request.allow.send(allow);
        }
        cx.notify();
    }

    pub(super) fn render_media_permission(&self, cx: &mut Context<Self>) -> Option<Div> {
        let tab = self.active;
        let request = self.tabs.get(&tab)?.media_permission.as_ref()?;
        let answer = |id, label, allow| {
            Button::new(id)
                .label(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.answer_media_permission(tab, allow, cx);
                }))
        };
        Some(
            h_flex()
                .flex_none()
                .px_3()
                .py_2()
                .gap_2()
                .plate(&Palette::of(cx))
                .text_color(style::frame_fg())
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_normal()
                        .child(question(request)),
                )
                .child(answer("media-block", "Block", false))
                .child(answer("media-allow", "Allow", true)),
        )
    }
}

fn question(request: &Request) -> String {
    let devices = match request.devices {
        Devices::Microphone => "microphone",
        Devices::Camera => "camera",
        Devices::Both => "microphone and camera",
    };
    format!("{} wants to use your {devices}", request.origin)
}
