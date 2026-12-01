//! Audio actions shared by the panel badge and the global launcher.

use gpui_kit::*;

use super::{Browser, MUTED, REMUTE};
use crate::browser::sidebar::icon_svg;
use crate::browser::style;
use crate::engine::TabId;
use crate::tabs::PanelId;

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
        let icon = self.panel_playback_icon(&tabs);
        let button = div()
            .id(("panel-audio", panel))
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

    fn panel_playback_icon(&self, tabs: &[TabId]) -> &'static [u8] {
        if tabs.iter().any(|&id| self.tab_is_audible(id)) {
            return REMUTE;
        }
        if tabs.iter().any(|id| self.tabs[id].media_paused) {
            return style::icon::AUDIO_PAUSED;
        }
        MUTED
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
                this.mute_panel_audio(panel, cx);
            }))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(|_, _, _, cx| cx.stop_propagation()),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_nav_audio(Some(panel), cx);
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

    fn mute_panel_audio(&mut self, panel: PanelId, cx: &mut Context<Self>) {
        let mut tabs = self.nav_audio_tabs(Some(panel));
        let mute = tabs.iter().any(|id| self.tab_is_audible(*id));
        tabs.retain(|id| self.tabs[id].muted != mute);
        self.mute_tabs(&tabs, mute, cx);
    }

    fn jump_to_panel_audio(&mut self, panel: PanelId, window: &mut Window, cx: &mut Context<Self>) {
        let tabs = self.nav_audio_tabs(Some(panel));
        let audible = tabs.iter().copied().find(|&id| self.tab_is_audible(id));
        if let Some(tab) = audible.or_else(|| tabs.first().copied()) {
            self.select_tab(tab, window, cx);
        }
    }

    pub(super) fn toggle_nav_audio(&mut self, panel: Option<PanelId>, cx: &mut Context<Self>) {
        let tabs = self.nav_audio_tabs(panel);
        let pause = tabs.iter().any(|id| self.tab_is_audible(*id));
        for id in tabs {
            let tab = &self.tabs[&id];
            let change = if pause {
                self.tab_is_audible(id)
            } else {
                tab.media_paused
            };
            if change {
                self.request_tab_playback(id, pause);
            }
        }
        cx.notify();
    }

    fn nav_audio_tabs(&self, panel: Option<PanelId>) -> Vec<TabId> {
        let ids = match panel {
            Some(panel) => self.tree.panel_tab_ids(panel, true),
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
            .panel_tab_ids(panel, false)
            .iter()
            .filter(|id| self.tabs[id].adornments.unread)
            .count()
    }
}
