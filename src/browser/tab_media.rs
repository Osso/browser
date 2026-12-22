//! Shared pause and resume actions for the tab row and sidebar navigation.

use gpui_kit::{
    Context, Div, InteractiveElement, MouseButton, Role, SharedString, Stateful,
    StatefulInteractiveElement,
};

use super::{Browser, TabState, ViewLifecycle};
use crate::engine::{Command, TabId};

impl TabState {
    pub(super) fn clear_media_playback(&mut self) {
        self.media_paused = false;
        self.requested_media_pause = None;
    }

    /// The tab's title, or its address where a page has an empty title.
    pub(super) fn accessible_name(&self) -> SharedString {
        title_or_address(self.display_title(), &self.url)
    }

    /// What a press on the tab's audio button does.
    fn audio_action(&self) -> &'static str {
        match (self.media_paused, self.muted) {
            (true, _) => "Resume",
            (false, true) => "Unmute",
            (false, false) => "Mute",
        }
    }
}

pub(super) fn title_or_address(title: &SharedString, url: &str) -> SharedString {
    if title.trim().is_empty() {
        url.to_owned().into()
    } else {
        title.clone()
    }
}

impl Browser {
    pub(super) fn bind_tab_audio_button(
        button: Stateful<Div>,
        id: TabId,
        tab: &TabState,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        button
            .role(Role::Button)
            .aria_label(format!("{} {}", tab.audio_action(), tab.accessible_name()))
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
