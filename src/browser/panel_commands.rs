//! Native equivalents of Sidebery's address-field panel commands.

use gpui_kit::{Context, Window};

use super::{Browser, SidebarView};
use crate::panel_layout::Panel;
use crate::prefs::Prefs;
use crate::tabs::PanelId;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PanelAction {
    Move,
    Switch,
}

impl PanelAction {
    fn preferences(self) -> (&'static str, &'static str) {
        match self {
            Self::Move => ("omnibox.move_to_panel", "omnibox.move_to_panel_prefix"),
            Self::Switch => ("omnibox.switch_to_panel", "omnibox.switch_to_panel_prefix"),
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Move => "Move tab to panel",
            Self::Switch => "Switch to panel",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct PanelCommand {
    pub(super) panel: PanelId,
    pub(super) action: PanelAction,
}

impl PanelCommand {
    pub(super) fn title(self, panel: &Panel) -> String {
        format!("{}: {}", self.action.label(), panel.name)
    }
}

pub(super) fn panel_command_query(input: &str) -> Option<&str> {
    input.trim_start().strip_prefix('=').map(str::trim)
}

pub(super) fn suggest_panel_commands(query: &str, prefs: &Prefs) -> Vec<PanelCommand> {
    if query.is_empty() {
        return Vec::new();
    }
    let query = query.to_lowercase();
    let actions = [PanelAction::Move, PanelAction::Switch];
    let mut matches = Vec::new();
    for action in actions {
        let (enabled, prefix) = action.preferences();
        if !prefs.bool(enabled) {
            continue;
        }
        let prefix = prefs.str(prefix).trim().to_lowercase();
        matches.extend(match_panel_action(
            action,
            &query,
            &prefix,
            prefs.panel_layout().panels(),
        ));
    }
    matches.sort_by_key(|&(priority, _)| std::cmp::Reverse(priority));
    matches.into_iter().map(|(_, command)| command).collect()
}

fn match_panel_action(
    action: PanelAction,
    query: &str,
    prefix: &str,
    panels: &[Panel],
) -> Vec<((bool, u8), PanelCommand)> {
    let prefixed = !prefix.is_empty() && query.starts_with(prefix);
    let needle = if prefixed {
        query[prefix.len()..].trim_start()
    } else {
        query
    };
    panels
        .iter()
        .filter_map(|panel| {
            let rank = match_rank(&panel.name.to_lowercase(), needle)?;
            Some((
                (prefixed, rank),
                PanelCommand {
                    action,
                    panel: panel.id,
                },
            ))
        })
        .collect()
}

fn match_rank(name: &str, needle: &str) -> Option<u8> {
    if name == needle {
        return Some(3);
    }
    if name.starts_with(needle) {
        return Some(2);
    }
    if name.contains(needle) {
        return Some(1);
    }
    let mut name_chars = name.chars();
    let subsequence = needle
        .chars()
        .all(|wanted| name_chars.any(|actual| actual == wanted));
    subsequence.then_some(0)
}

impl Browser {
    pub(super) fn apply_panel_command(
        &mut self,
        command: PanelCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.panel_exists(command.panel) {
            return;
        }
        match command.action {
            PanelAction::Switch => self.select_panel(command.panel, window, cx),
            PanelAction::Move => self.move_active_tab_by_address(command.panel, window, cx),
        }
        self.focus_content(window, cx);
    }

    fn move_active_tab_by_address(
        &mut self,
        panel: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let from = self.sidebar_destination();
        if !self.tree.move_single_tab_to_panel_end(self.active, panel) {
            return;
        }
        self.sidebar_view = SidebarView::Tabs;
        self.selection.clear();
        self.select_tab(self.active, window, cx);
        self.sidebar_panel_changed(from, window, cx);
        self.fill_empty_panels(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::PrefValue;

    #[test]
    fn empty_prefixes_offer_both_panel_actions_only_in_command_mode() {
        let dir = tempfile::tempdir().unwrap();
        let prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        assert_eq!(prefs.str("omnibox.switch_to_panel_prefix"), "");
        assert_eq!(prefs.str("omnibox.move_to_panel_prefix"), "");
        assert_eq!(panel_command_query("red"), None);
        let query = panel_command_query("  = RdDt ").unwrap();
        let titles: Vec<_> = suggest_panel_commands(query, &prefs)
            .into_iter()
            .map(|command| command.title(prefs.panel_layout().find(command.panel).unwrap()))
            .collect();
        assert_eq!(
            titles,
            ["Move tab to panel: Reddit", "Switch to panel: Reddit"]
        );
        assert!(suggest_panel_commands("nonexistent", &prefs).is_empty());
    }

    #[test]
    fn custom_prefixes_distinguish_actions_and_toggles_remove_them() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        prefs
            .set(
                "omnibox.switch_to_panel_prefix",
                PrefValue::Str("sw".into()),
            )
            .unwrap();
        prefs
            .set("omnibox.move_to_panel_prefix", PrefValue::Str("mv".into()))
            .unwrap();
        assert_eq!(
            suggest_panel_commands("sw you", &prefs),
            [PanelCommand {
                panel: 2,
                action: PanelAction::Switch
            }]
        );
        assert_eq!(
            suggest_panel_commands("mvYou", &prefs),
            [PanelCommand {
                panel: 2,
                action: PanelAction::Move
            }]
        );
        prefs
            .set("omnibox.switch_to_panel", PrefValue::Bool(false))
            .unwrap();
        assert!(suggest_panel_commands("sw you", &prefs).is_empty());
        prefs
            .set("omnibox.move_to_panel", PrefValue::Bool(false))
            .unwrap();
        assert!(suggest_panel_commands("youtube", &prefs).is_empty());
    }
}
