//! Sidebar state for a tab media action in flight.

use std::sync::Arc;

use futures::channel::oneshot;
use gpui_kit::{
    Context, Div, InteractiveElement, MouseButton, Stateful, StatefulInteractiveElement,
};

use crate::browser::{Browser, ViewLifecycle};
use crate::engine::{Command, TabId};

#[derive(Default)]
pub(in crate::browser) struct MediaControls {
    pub paused: bool,
    request: Option<Arc<()>>,
}

impl Browser {
    pub(in crate::browser) fn bind_audio_button(
        button: Stateful<Div>,
        id: TabId,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        button
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.click_audio_badge(id, cx);
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_tab_playback(id, cx);
                }),
            )
    }

    fn click_audio_badge(&mut self, id: TabId, cx: &mut Context<Self>) {
        if self
            .tabs
            .get(&id)
            .is_some_and(|tab| tab.adornments.media.paused)
        {
            self.toggle_tab_playback(id, cx);
        } else {
            self.toggle_mute(id, cx);
        }
    }

    fn toggle_tab_playback(&mut self, id: TabId, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(&id) else {
            return;
        };
        if tab.view == ViewLifecycle::Unloaded || tab.adornments.media.request.is_some() {
            return;
        }
        let media = &mut tab.adornments.media;
        let request = Arc::new(());
        media.request = Some(request.clone());
        let (reply, result) = oneshot::channel();
        self.engine.send(Command::SetMediaPaused {
            tab: id,
            paused: !media.paused,
            reply,
        });
        cx.spawn(async move |browser, cx| {
            let result = result
                .await
                .unwrap_or_else(|error| Err(format!("Media request interrupted: {error}")));
            let _ = browser.update(cx, |browser, cx| {
                browser.finish_tab_playback(id, request, result, cx)
            });
        })
        .detach();
    }

    fn finish_tab_playback(
        &mut self,
        id: TabId,
        request: Arc<()>,
        result: Result<bool, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(tab) = self.tabs.get_mut(&id) else {
            return;
        };
        let media = &mut tab.adornments.media;
        if !media
            .request
            .as_ref()
            .is_some_and(|pending| Arc::ptr_eq(pending, &request))
        {
            return;
        }
        media.request = None;
        match result {
            Ok(paused) => media.paused = paused,
            Err(error) => log::warn!("tab {id}: {error}"),
        }
        cx.notify();
    }
}
