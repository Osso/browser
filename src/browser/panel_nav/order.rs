//! Drag ordering of navigation controls in the saved token list.

use gpui_kit::*;

use super::{Browser, NavControl, PanelDragPreview, style};
use crate::prefs::PrefValue;

#[derive(Clone, Copy)]
struct DraggedControl(&'static str);

fn token(control: NavControl) -> &'static str {
    match control {
        NavControl::AddPanel => "add_tp",
        NavControl::Settings => "settings",
        NavControl::Search => "search",
        NavControl::Remute => "remute_audio_tabs",
        NavControl::Collapse => "collapse",
        NavControl::Expand => "expand",
        NavControl::Bookmarks => "bookmarks",
        NavControl::History => "history",
        NavControl::RecentlyClosed => "recently_closed",
    }
}

fn reorder(text: &str, source: &str, target: &str) -> Option<String> {
    if source == target {
        return None;
    }
    let mut tokens: Vec<_> = text.split_whitespace().collect();
    if let Some(from) = tokens.iter().position(|&item| item == source) {
        tokens.remove(from);
    }
    let index = tokens
        .iter()
        .position(|&item| item == target)
        .unwrap_or(tokens.len());
    tokens.insert(index, source);
    Some(tokens.join(" "))
}

impl Browser {
    pub(super) fn bind_nav_control_drag(
        &self,
        button: Stateful<Div>,
        control: NavControl,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let control = token(control);
        let background = self.sidebar_appearance.toolbar_bg();
        let foreground = self.sidebar_appearance.toolbar_fg();
        let button = button.on_drag(DraggedControl(control), move |_, _, _, cx| {
            cx.new(|_| PanelDragPreview {
                label: label.into(),
                background,
                foreground,
            })
        });
        self.bind_nav_control_drop(button, control, cx)
    }

    pub(super) fn bind_nav_control_drop(
        &self,
        button: Stateful<Div>,
        target: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        button
            .drag_over::<DraggedControl>(move |button, dragged, _, _| {
                if target == dragged.0 {
                    button
                } else {
                    button.border_1().border_color(style::accent())
                }
            })
            .on_drop(cx.listener(move |this, dragged: &DraggedControl, _, cx| {
                this.reorder_nav_control(dragged.0, target, cx);
            }))
    }

    fn reorder_nav_control(&self, source: &str, target: &str, cx: &mut Context<Self>) {
        let mut prefs = self.prefs.borrow_mut();
        let Some(updated) = reorder(prefs.str("sidebar.nav_layout"), source, target) else {
            return;
        };
        if let Err(error) = prefs.set("sidebar.nav_layout", PrefValue::Str(updated)) {
            log::error!("reorder navigation controls: {error}");
            return;
        }
        cx.refresh_windows();
    }
}

#[cfg(test)]
mod tests {
    use super::reorder;

    #[test]
    fn moving_static_controls_preserves_the_other_nav_tokens() {
        assert_eq!(
            reorder("panels add_tp sp-0 settings", "settings", "panels").as_deref(),
            Some("settings panels add_tp sp-0")
        );
        assert_eq!(
            reorder("panels add_tp sp-0 settings", "bookmarks", "add_tp").as_deref(),
            Some("panels bookmarks add_tp sp-0 settings")
        );
    }
}
