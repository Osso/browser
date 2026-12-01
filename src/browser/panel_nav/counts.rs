use gpui_kit::*;

use super::{Browser, style};
use crate::panel_layout::{AuxiliaryPanel, AuxiliaryPanelKind};
use crate::tabs::PanelId;

impl Browser {
    pub(super) fn nav_panel_count(&self, panel: PanelId, active: bool) -> Option<String> {
        let prefs = self.prefs.borrow();
        if !prefs.bool("sidebar.nav_counts") {
            return None;
        }
        let filter = self.sidebar_search.needle().filter(|_| active);
        let count = match filter {
            Some(query) => self
                .tree
                .panel_tab_ids(panel, false)
                .into_iter()
                .filter(|&id| self.tab_matches_search(id, query))
                .count(),
            None => {
                let local_pins = prefs.str("tabs.pinned_position") == "panel";
                self.tree.panel_tab_ids(panel, local_pins).len()
            }
        };
        nav_count_label(count)
    }

    pub(super) fn nav_auxiliary_count(
        &self,
        panel: &AuxiliaryPanel,
        active: bool,
    ) -> Option<String> {
        if panel.kind != AuxiliaryPanelKind::Bookmarks
            || !self.prefs.borrow().bool("sidebar.nav_counts")
        {
            return None;
        }
        let filter = self.sidebar_search.needle().filter(|_| active);
        nav_count_label(self.bookmark_nav_count(panel.root, filter, panel.recent))
    }
}

fn nav_count_label(count: usize) -> Option<String> {
    (count != 0).then(|| count.to_string())
}

pub(super) fn count_badge(count: String, picker: bool, color: Rgba) -> Div {
    div()
        .absolute()
        .top_0()
        .right(style::scaled_px(if picker { style::MARGIN } else { 0. }))
        .text_size(style::scaled_px(style::NAV_COUNT_FONT))
        .line_height(style::scaled_px(style::NAV_COUNT_LINE))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .child(count)
}
