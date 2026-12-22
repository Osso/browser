//! Audio actions shared by the panel badge and the global launcher.

use gpui_kit::*;

use super::{Browser, MUTED, REMUTE};
use crate::browser::sidebar::icon_svg;
use crate::browser::style;
use crate::engine::TabId;
use crate::tabs::PanelId;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Playback {
    Audible,
    Paused,
    Muted,
}

impl Playback {
    fn icon(self) -> &'static [u8] {
        match self {
            Self::Audible => REMUTE,
            Self::Paused => style::icon::AUDIO_PAUSED,
            Self::Muted => MUTED,
        }
    }

    /// What a press on the panel's audio button does.
    fn press_action(self) -> &'static str {
        match self {
            Self::Audible => "Mute",
            Self::Paused => "Resume",
            Self::Muted => "Unmute",
        }
    }
}

impl Browser {
    pub(super) fn render_panel_audio(
        &self,
        panel: PanelId,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let tabs = self.nav_audio_tabs(Some(panel));
        if tabs.is_empty() {
            return None;
        }
        let playback = self.panel_playback(&tabs);
        let icon = playback.icon();
        let name = &self.panel(panel).name;
        let button = div()
            .id(("panel-audio", panel))
            .role(Role::Button)
            .aria_label(format!("{} {name}", playback.press_action()))
            .absolute()
            .bottom_0()
            .left_0()
            .cursor_pointer()
            .rounded_full()
            .bg(self.sidebar_appearance.toolbar_bg())
            .child(icon_svg(
                icon,
                style::AUDIO_ICON_SIZE,
                self.sidebar_appearance.frame_fg(),
            ));
        Some(self.bind_audio_button(button, panel, cx))
    }

    fn panel_playback(&self, tabs: &[TabId]) -> Playback {
        if tabs.iter().any(|&id| self.tab_is_audible(id)) {
            return Playback::Audible;
        }
        if tabs.iter().any(|id| self.tabs[id].media_paused) {
            return Playback::Paused;
        }
        Playback::Muted
    }

    fn bind_audio_button(
        &self,
        button: Stateful<Div>,
        panel: PanelId,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        button
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.click_panel_audio(panel, cx);
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.middle_click_panel_audio(panel, cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.jump_to_panel_audio(panel, window, cx);
                }),
            )
    }

    fn click_panel_audio(&mut self, panel: PanelId, cx: &mut Context<Self>) {
        let mut tabs = self.nav_audio_tabs(Some(panel));
        match self.panel_playback(&tabs) {
            Playback::Paused => self.resume_audio_tabs(tabs),
            Playback::Audible => {
                tabs.retain(|&id| self.tab_is_audible(id));
                self.mute_tabs(&tabs, true, cx);
            }
            Playback::Muted => {
                tabs.retain(|id| self.tabs[id].muted);
                self.mute_tabs(&tabs, false, cx);
            }
        }
        cx.notify();
    }

    fn middle_click_panel_audio(&mut self, panel: PanelId, cx: &mut Context<Self>) {
        let tabs = self.nav_audio_tabs(Some(panel));
        let paused = self.panel_playback(&tabs) == Playback::Paused;
        for id in tabs {
            if paused {
                self.update_tab(id, |tab| tab.clear_media_playback());
            } else {
                self.request_tab_playback(id, true);
            }
        }
        cx.notify();
    }

    fn resume_audio_tabs(&mut self, tabs: Vec<TabId>) {
        for id in tabs {
            if self.tabs[&id].media_paused {
                self.request_tab_playback(id, false);
            }
        }
    }

    fn jump_to_panel_audio(&mut self, panel: PanelId, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = self.nav_audio_tabs(Some(panel));
        let Some(&tab) = tabs.first() else { return };
        if tab != self.active {
            self.select_tab(tab, window, cx);
        } else if let Some(previous) = self.previous_window_activation() {
            self.reveal_and_activate(previous, window, cx);
        }
    }

    pub(super) fn toggle_global_audio(&mut self, cx: &mut Context<Self>) {
        let tabs = self.nav_audio_tabs(None);
        let audible: Vec<_> = tabs
            .iter()
            .copied()
            .filter(|&id| self.tab_is_audible(id))
            .collect();
        if audible.is_empty() {
            let paused: Vec<_> = tabs
                .into_iter()
                .filter(|id| self.tabs[id].media_paused)
                .collect();
            if paused.len() == 1 {
                self.resume_audio_tabs(paused);
            }
        } else {
            for id in audible {
                self.request_tab_playback(id, true);
            }
        }
        cx.notify();
    }

    fn nav_audio_tabs(&self, panel: Option<PanelId>) -> Vec<TabId> {
        let ids = match panel {
            Some(panel) => {
                let local_pins = self.prefs.borrow().str("tabs.pinned_position") == "panel";
                self.tree.panel_tab_ids(panel, local_pins)
            }
            None => self.tree.ids().collect(),
        };
        ids.into_iter()
            .filter(|id| {
                let tab = &self.tabs[id];
                !self.is_unloaded(*id) && (tab.playing || tab.muted || tab.media_paused)
            })
            .collect()
    }

    fn tab_is_audible(&self, id: TabId) -> bool {
        let tab = &self.tabs[&id];
        tab.playing && !tab.muted && !tab.media_paused
    }

    pub(super) fn panel_update_count(&self, panel: PanelId) -> usize {
        self.tree
            .iter_panel_tab_ids(panel, false)
            .filter(|id| self.tabs[id].adornments.unread)
            .count()
    }
}

#[cfg(test)]
mod tests {
    use super::Playback;
    use crate::browser::style::icon::AUDIO_PAUSED;

    #[test]
    fn playback_states_show_their_audio_status_icons() {
        assert_eq!(
            Playback::Audible.icon(),
            include_bytes!("../../../assets/icons/loud.svg")
        );
        assert_eq!(Playback::Paused.icon(), AUDIO_PAUSED);
        assert_eq!(
            Playback::Muted.icon(),
            include_bytes!("../../../assets/icons/mute.svg")
        );
    }
}
