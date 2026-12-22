use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use super::{Browser, PanelId, TabId, TabState, scaled_px, style};

#[derive(Clone, Copy, PartialEq, Eq)]
enum PinPosition {
    Top,
    Panel,
    Left,
    Right,
}

#[derive(Clone, Copy)]
pub(super) struct PinLayout {
    position: PinPosition,
    pub(super) list: bool,
}

impl PinLayout {
    pub(super) fn is_side(self) -> bool {
        matches!(self.position, PinPosition::Left | PinPosition::Right)
    }

    pub(super) fn vertical_slots(self) -> bool {
        self.list || self.is_side()
    }
}

impl Browser {
    fn pin_layout(&self) -> PinLayout {
        let prefs = self.prefs.borrow();
        let position = match prefs.str("tabs.pinned_position") {
            "panel" => PinPosition::Panel,
            "left" => PinPosition::Left,
            "right" => PinPosition::Right,
            _ => PinPosition::Top,
        };
        let list = matches!(position, PinPosition::Top | PinPosition::Panel)
            && prefs.bool("tabs.pinned_list");
        PinLayout { position, list }
    }

    pub(in crate::browser) fn pinned_titles_visible(&self) -> bool {
        self.pin_layout().list
    }

    pub(in crate::browser) fn pinned_ids_in_sidebar(&self, panel: PanelId) -> Vec<TabId> {
        let scope = (self.pin_layout().position == PinPosition::Panel).then_some(panel);
        self.tree.pins_in_scope(scope)
    }

    pub(super) fn render_tab_sidebar(
        &self,
        panel: PanelId,
        inline: Option<TabId>,
        cx: &mut Context<Browser>,
    ) -> AnyElement {
        let layout = self.pin_layout();
        let pins = self.render_pinned_bar(self.pinned_ids_in_sidebar(panel), layout, cx);
        let pinned_preview = inline
            .filter(|id| self.tree.is_pinned(*id))
            .and_then(|id| self.render_inline_hover(id, cx));
        let rows = v_flex()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .children(pinned_preview)
            .child(self.render_tab_list(panel, inline, cx));
        match layout.position {
            PinPosition::Left => h_flex().flex_1().min_h_0().child(pins).child(rows),
            PinPosition::Right => h_flex().flex_1().min_h_0().child(rows).child(pins),
            _ => v_flex().flex_1().min_h_0().child(pins).child(rows),
        }
        .into_any_element()
    }
}

pub(super) fn pin_title(tab: &TabState, editor: Option<impl IntoElement>) -> Div {
    let title = match editor {
        Some(editor) => div().flex_1().min_w_0().child(editor),
        None => div().truncate().child(tab.display_title().clone()),
    };
    h_flex()
        .size_full()
        .items_center()
        .pl(scaled_px(style::PINNED_SIZE))
        .pr(scaled_px(style::PINNED_SIZE))
        .child(title)
}

#[cfg(test)]
mod tests {
    use super::{PinLayout, PinPosition};

    #[test]
    fn pins_use_vertical_slots_in_list_mode_or_a_side_column() {
        let layout = |position, list| PinLayout { position, list };
        assert!(!layout(PinPosition::Top, false).vertical_slots());
        assert!(layout(PinPosition::Top, true).vertical_slots());
        assert!(layout(PinPosition::Left, false).vertical_slots());
        assert!(layout(PinPosition::Right, false).vertical_slots());
    }
}
