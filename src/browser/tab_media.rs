//! Shared pause and resume actions for the tab row and sidebar navigation.

use gpui_kit::{
    Context, Div, InteractiveElement, MouseButton, Stateful, StatefulInteractiveElement,
};

use super::{Browser, TabState, ViewLifecycle};
use crate::engine::{Command, TabId};

impl TabState {
    pub(super) fn clear_media_playback(&mut self) {
        self.media_paused = false;
        self.requested_media_pause = None;
    }
}

impl Browser {
    pub(super) fn bind_tab_audio_button(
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
                    if let Some(tab) = this.tabs.get(&id) {
                        this.request_tab_playback(id, !tab.media_paused);
                    }
                }),
            )
    }

    fn click_audio_badge(&mut self, id: TabId, cx: &mut Context<Self>) {
        if self.tabs.get(&id).is_some_and(|tab| tab.media_paused) {
            self.request_tab_playback(id, false);
        } else {
            self.toggle_mute(id, cx);
        }
    }

    pub(super) fn request_tab_playback(&mut self, id: TabId, paused: bool) {
        let Some(tab) = self.tabs.get_mut(&id) else {
            return;
        };
        if tab.view == ViewLifecycle::Unloaded || tab.requested_media_pause.is_some() {
            return;
        }
        tab.requested_media_pause = Some(paused);
        self.engine.send(Command::SetMediaPaused(id, paused));
    }

    pub(super) fn finish_tab_playback(
        &mut self,
        id: TabId,
        requested: bool,
        result: Result<bool, String>,
    ) {
        let Some(tab) = self.tabs.get_mut(&id) else {
            return;
        };
        if tab.view == ViewLifecycle::Unloaded || tab.requested_media_pause != Some(requested) {
            return;
        }
        tab.requested_media_pause = None;
        match result {
            Ok(paused) => tab.media_paused = paused,
            Err(error) => log::warn!("tab {id}: {error}"),
        }
    }
}
