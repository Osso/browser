//! Resolve and persist mixed navigation order from the drag handles.

use std::collections::HashSet;

use gpui_kit::*;

use super::{Browser, NavControl, PanelDragPreview};
use crate::panel_layout::nav_panel_id;
use crate::tabs::PanelId;

#[derive(Clone)]
struct DraggedNavItem(String);

pub(super) fn control_token(control: NavControl) -> &'static str {
    match control {
        NavControl::AddPanel => "add_tp",
        NavControl::Settings => "settings",
        NavControl::Search => "search",
        NavControl::Remute => "remute_audio_tabs",
        NavControl::Collapse => "collapse",
        NavControl::Expand => "expand",
        #[cfg(feature = "bookmarks")]
        NavControl::Bookmarks => "bookmarks",
        #[cfg(not(feature = "bookmarks"))]
        NavControl::Bookmarks => {
            unreachable!("bookmarks is not a nav control without the bookmarks feature")
        }
        NavControl::History => "history",
        NavControl::RecentlyClosed => "recently_closed",
    }
}

pub(super) fn panel_token(id: PanelId) -> String {
    format!("panel-{id}")
}

fn expand_panels(text: &str, registered: &[PanelId]) -> Vec<String> {
    let explicit: HashSet<_> = text.split_whitespace().filter_map(nav_panel_id).collect();
    let missing = registered.iter().filter(|id| !explicit.contains(id));
    let mut missing = missing.map(|&id| panel_token(id));
    let registered: HashSet<_> = registered.iter().copied().collect();
    let mut tokens = Vec::new();
    for token in text.split_whitespace() {
        if token == "panels" {
            tokens.extend(missing.by_ref());
        }
        if let Some(id) = nav_panel_id(token)
            && !registered.contains(&id)
        {
            continue;
        }
        tokens.push(token.to_owned());
    }
    tokens
}

fn reorder(mut tokens: Vec<String>, source: &str, target: &str) -> Option<String> {
    if source == target {
        return None;
    }
    let from = tokens.iter().position(|item| item == source);
    let to = tokens.iter().position(|item| item == target)?;
    if let Some(from) = from {
        tokens.remove(from);
    }
    tokens.insert(to, source.to_owned());
    Some(tokens.join(" "))
}

fn insert_default_token(tokens: &mut Vec<String>, token: &str) {
    if tokens.iter().any(|item| item == token) {
        return;
    }
    let index = if token == "hdn" {
        tokens
            .iter()
            .rposition(|item| nav_panel_id(item).is_some())
            .map_or(0, |index| index + 1)
    } else {
        tokens
            .iter()
            .position(|item| item == "settings")
            .unwrap_or(tokens.len())
    };
    tokens.insert(index, token.to_owned());
}

impl Browser {
    pub(super) fn bind_nav_drag(
        &self,
        button: Stateful<Div>,
        token: String,
        label: SharedString,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let background = self.sidebar_appearance.toolbar_bg();
        let foreground = self.sidebar_appearance.toolbar_fg();
        let button = button.on_drag(DraggedNavItem(token.clone()), move |_, _, _, cx| {
            cx.new(|_| PanelDragPreview {
                label: label.clone(),
                background,
                foreground,
            })
        });
        let target = token.clone();
        let accent = self.sidebar_appearance.accent_mark();
        button
            .drag_over::<DraggedNavItem>(move |button, dragged, _, _| {
                if target == dragged.0 {
                    return button;
                }
                button.border_1().border_color(accent)
            })
            .on_drop(cx.listener(move |this, dragged: &DraggedNavItem, _, cx| {
                this.reorder_nav_items(&dragged.0, &token, cx);
            }))
    }

    fn reorder_nav_items(&self, source: &str, target: &str, cx: &mut Context<Self>) {
        let mut prefs = self.prefs.borrow_mut();
        let registered = prefs.panel_layout().expanded_nav_ids();
        let mut tokens = expand_panels(prefs.str("sidebar.nav_layout"), &registered);
        insert_default_token(&mut tokens, target);
        let Some(updated) = reorder(tokens, source, target) else {
            return;
        };
        if let Err(error) = prefs.save_nav_order(updated) {
            log::error!("reorder navigation: {error}");
            return;
        }
        drop(prefs);
        self.session_changed(cx);
        crate::browser_app::refresh_preferences(cx);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{control_token, expand_panels, insert_default_token, reorder};
    use crate::panel_layout::{NavControl, NavItem, nav_items};

    #[test]
    fn every_control_token_parses_back_to_its_control() {
        use NavControl::*;
        let controls = [
            AddPanel,
            Settings,
            Search,
            Remute,
            Collapse,
            Expand,
            #[cfg(feature = "bookmarks")]
            Bookmarks,
            History,
            RecentlyClosed,
        ];
        let layout = controls.map(control_token).join(" ") + " panels";
        let parsed = nav_items(&layout).unwrap();
        let mut expected = controls.map(NavItem::Control).to_vec();
        expected.push(NavItem::Panels);
        assert_eq!(parsed, expected);
    }

    #[test]
    fn moving_items_persists_mixed_navigation_around_individual_panels() {
        let original = "panels add_tp sp-0 sd-0 settings";
        let registered = [4, 9, 15];
        let tokens = expand_panels(original, &registered);
        let moved = reorder(tokens, "sd-0", "panel-9").unwrap();
        assert_eq!(
            moved,
            "panel-4 sd-0 panel-9 panel-15 panels add_tp sp-0 settings"
        );
        let tokens = expand_panels(&moved, &registered);
        let moved = reorder(tokens, "sp-0", "panel-4").unwrap();
        assert_eq!(
            moved,
            "sp-0 panel-4 sd-0 panel-9 panel-15 panels add_tp settings"
        );
        let tokens = expand_panels(&moved, &registered);
        let moved = reorder(tokens, "panel-4", "panel-9").unwrap();
        assert_eq!(
            moved,
            "sp-0 sd-0 panel-9 panel-4 panel-15 panels add_tp settings"
        );
        let mut tokens = expand_panels(&moved, &[4, 15, 20]);
        insert_default_token(&mut tokens, "hdn");
        let moved = reorder(tokens, "hdn", "sd-0").unwrap();
        assert_eq!(
            moved,
            "sp-0 hdn sd-0 panel-4 panel-15 panel-20 panels add_tp settings"
        );
    }

    #[test]
    fn missing_drop_targets_join_the_layout_at_their_default_slot() {
        let layout = |text: &str| text.split(' ').map(str::to_owned).collect::<Vec<_>>();
        let mut tokens = layout("sp-0 panel-4 panel-9 add_tp settings sd-0");
        insert_default_token(&mut tokens, "hdn");
        assert_eq!(
            tokens,
            layout("sp-0 panel-4 panel-9 hdn add_tp settings sd-0")
        );
        insert_default_token(&mut tokens, "add_tp");
        insert_default_token(&mut tokens, "hdn");
        insert_default_token(&mut tokens, "sp-1");
        assert_eq!(
            tokens,
            layout("sp-0 panel-4 panel-9 hdn add_tp sp-1 settings sd-0")
        );

        let mut tokens = layout("add_tp sp-0");
        insert_default_token(&mut tokens, "hdn");
        insert_default_token(&mut tokens, "sd-0");
        assert_eq!(tokens, layout("hdn add_tp sp-0 sd-0"));
    }
}
