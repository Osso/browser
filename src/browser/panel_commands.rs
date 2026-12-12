//! Commands offered after `=` in the address field.

use std::collections::HashSet;

use gpui_kit::{App, Context, Window};

use super::{Browser, GROUP_URL, SidebarView};
#[cfg(feature = "containers")]
use crate::containers::ContainerId;
use crate::engine::TabId;
use crate::panel_layout::PanelIcon;
use crate::prefs::Prefs;
use crate::tabs::Drop;
#[cfg(feature = "panels")]
use crate::tabs::PanelId;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum PanelCommand {
    #[cfg(feature = "panels")]
    Move(PanelId),
    #[cfg(feature = "panels")]
    Switch(PanelId),
    #[cfg(feature = "containers")]
    Reopen(Option<ContainerId>),
    MoveToGroup(TabId),
}

pub(super) struct CommandTarget {
    pub command: PanelCommand,
    pub name: String,
    pub icon: &'static [u8],
}

impl PanelCommand {
    fn properties(&self) -> (&'static str, &'static str, &'static str) {
        match self {
            #[cfg(feature = "panels")]
            Self::Move(_) => (
                "omnibox.move_to_panel",
                "omnibox.move_to_panel_prefix",
                "Move tab to panel",
            ),
            #[cfg(feature = "panels")]
            Self::Switch(_) => (
                "omnibox.switch_to_panel",
                "omnibox.switch_to_panel_prefix",
                "Switch to panel",
            ),
            #[cfg(feature = "containers")]
            Self::Reopen(_) => (
                "omnibox.reopen_in_container",
                "omnibox.reopen_in_container_prefix",
                "Reopen tab in container",
            ),
            Self::MoveToGroup(_) => (
                "omnibox.move_to_group",
                "omnibox.move_to_group_prefix",
                "Move tab to group",
            ),
        }
    }
}

impl CommandTarget {
    pub(super) fn title(&self) -> String {
        let (_, _, verb) = self.command.properties();
        format!("{verb}: {}", self.name)
    }

    fn rank(&self, query: &str, prefs: &Prefs) -> Option<(bool, u8)> {
        let (enabled, prefix, _) = self.command.properties();
        if !prefs.bool(enabled) {
            return None;
        }
        let prefix = prefs.str(prefix).trim().to_lowercase();
        let stripped = query.strip_prefix(&prefix).filter(|_| !prefix.is_empty());
        let needle = stripped.map_or(query, str::trim_start);
        let rank = match_rank(&self.name.to_lowercase(), needle)?;
        Some((stripped.is_some(), rank))
    }
}

pub(super) fn panel_command_query(input: &str) -> Option<&str> {
    input.trim_start().strip_prefix('=').map(str::trim)
}

pub(super) fn suggest_panel_commands(
    query: &str,
    prefs: &Prefs,
    additional: &[CommandTarget],
) -> Vec<(PanelCommand, String, &'static [u8])> {
    if query.is_empty() {
        return Vec::new();
    }
    let query = query.to_lowercase();
    #[cfg(feature = "panels")]
    let panel_targets = panel_targets(prefs);
    #[cfg(feature = "panels")]
    let candidates = panel_targets.iter().chain(additional);
    #[cfg(not(feature = "panels"))]
    let candidates = additional.iter();
    let mut matches: Vec<_> = candidates
        .filter_map(|target| Some((target.rank(&query, prefs)?, target)))
        .collect();
    matches.sort_by_key(|&(priority, _)| std::cmp::Reverse(priority));
    matches
        .into_iter()
        .map(|(_, target)| (target.command.clone(), target.title(), target.icon))
        .collect()
}

#[cfg(feature = "panels")]
fn panel_targets(prefs: &Prefs) -> Vec<CommandTarget> {
    prefs
        .panel_layout()
        .panels()
        .iter()
        .flat_map(|panel| {
            [PanelCommand::Move(panel.id), PanelCommand::Switch(panel.id)].map(|command| {
                CommandTarget {
                    command,
                    name: panel.name.clone(),
                    icon: panel.icon.asset(),
                }
            })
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
    pub(super) fn additional_address_targets(&self) -> Vec<CommandTarget> {
        let excluded = self.excluded_address_groups();
        let local = self
            .tree
            .ids()
            .filter(|id| !excluded.contains(id))
            .filter_map(|id| self.address_group_target(id));
        if self.is_internal_tab(self.active) {
            return local.collect();
        }
        #[cfg(feature = "containers")]
        {
            local.chain(self.address_container_targets()).collect()
        }
        #[cfg(not(feature = "containers"))]
        {
            local.collect()
        }
    }

    fn remote_group_targets(&self, cx: &App) -> Vec<CommandTarget> {
        let mut targets = Vec::new();
        for window in self.normal_window_targets(cx) {
            let Some(browser) = window.entity() else {
                continue;
            };
            let browser = browser.read(cx);
            targets.extend(
                browser
                    .tree
                    .ids()
                    .filter_map(|id| browser.address_group_target(id)),
            );
        }
        targets
    }

    pub(super) fn refresh_address_targets(&self, cx: &mut Context<Self>) {
        let mut targets = self.additional_address_targets();
        targets.extend(self.remote_group_targets(cx));
        self.toolbar.update(cx, |toolbar, cx| {
            toolbar.set_address_targets(targets);
            toolbar.refresh_suggestions(cx);
            cx.notify();
        });
    }

    #[cfg(feature = "containers")]
    fn address_container_targets(&self) -> Vec<CommandTarget> {
        let current = self
            .tabs
            .get(&self.active)
            .and_then(|tab| tab.container.as_ref());
        let containers = self
            .ordered_containers()
            .into_iter()
            .filter(|item| Some(&item.id) != current);
        let containers = containers.map(|item| CommandTarget {
            command: PanelCommand::Reopen(Some(item.id.clone())),
            name: item.name.clone(),
            icon: PanelIcon::container_icon(&item.icon).asset(),
        });
        let temporary = current.is_some().then(|| CommandTarget {
            command: PanelCommand::Reopen(None),
            name: "No container".into(),
            icon: PanelIcon::Fingerprint.asset(),
        });
        containers.chain(temporary).collect()
    }

    fn excluded_address_groups(&self) -> HashSet<TabId> {
        self.tree
            .branch(self.active)
            .into_iter()
            .chain(self.tree.parent_tab(self.active))
            .collect()
    }

    pub(super) fn address_group_target(&self, id: TabId) -> Option<CommandTarget> {
        let state = self.tabs.get(&id)?;
        if state.url != GROUP_URL || self.tree.is_pinned(id) {
            return None;
        }
        Some(CommandTarget {
            command: PanelCommand::MoveToGroup(id),
            name: state.display_title().to_string(),
            icon: PanelIcon::Tabs.asset(),
        })
    }

    pub(super) fn apply_panel_command(
        &mut self,
        command: &PanelCommand,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match command {
            #[cfg(feature = "panels")]
            PanelCommand::Switch(panel) if self.panel_exists(*panel) => {
                self.select_panel(*panel, window, cx)
            }
            #[cfg(feature = "panels")]
            PanelCommand::Move(panel) if self.panel_exists(*panel) => {
                self.move_active_tab_by_address(*panel, window, cx)
            }
            #[cfg(feature = "containers")]
            PanelCommand::Reopen(container)
                if self.can_reopen_from_address(container.as_deref()) =>
            {
                self.reopen_menu_tabs(&[self.active], container.clone(), window, cx)
            }
            PanelCommand::MoveToGroup(group) => {
                if self.address_group_target(*group).is_none() {
                    self.move_active_to_window_group(*group, window, cx);
                    return;
                }
                self.move_active_to_group(*group, window, cx);
            }
            #[cfg(any(feature = "panels", feature = "containers"))]
            _ => return,
        }
        self.focus_content(window, cx);
    }

    #[cfg(feature = "containers")]
    fn can_reopen_from_address(&self, container: Option<&str>) -> bool {
        !self.is_internal_tab(self.active)
            && container.is_none_or(|id| self.containers.find(id).is_some())
    }

    #[cfg(feature = "panels")]
    fn move_active_tab_by_address(
        &mut self,
        panel: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.tree.move_single_tab_to_panel_end(self.active, panel) {
            self.finish_address_move(window, cx);
        }
    }

    fn move_active_to_group(&mut self, group: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if self.address_group_target(group).is_none()
            || self.excluded_address_groups().contains(&group)
        {
            return;
        }
        let Some(panel) = self.tree.panel(group) else {
            return;
        };
        let drop = Drop {
            panel,
            parent: Some(group),
            before: None,
        };
        if self.tree.move_branch(self.active, drop) {
            self.finish_address_move(window, cx);
        }
    }

    fn finish_address_move(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let from = self.sidebar_destination();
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

    #[cfg(feature = "containers")]
    #[test]
    fn default_prefixes_match_case_insensitive_panel_container_and_group_names() {
        let dir = tempfile::tempdir().unwrap();
        let prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        let extra = [
            CommandTarget {
                command: PanelCommand::Reopen(Some("work".into())),
                name: "Work".into(),
                icon: b"",
            },
            CommandTarget {
                command: PanelCommand::MoveToGroup(51),
                name: "Work notes".into(),
                icon: b"",
            },
        ];
        let query = panel_command_query("  = WoRK ").unwrap();
        let titles: Vec<_> = suggest_panel_commands(query, &prefs, &extra)
            .into_iter()
            .map(|(_, title, _)| title)
            .collect();
        assert_eq!(
            titles,
            [
                "Reopen tab in container: Work",
                "Move tab to group: Work notes"
            ]
        );
        assert_eq!(panel_command_query("work"), None);
    }

    #[test]
    fn command_toggles_and_prefixes_disambiguate_same_named_destinations() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        let command = PanelCommand::MoveToGroup(52);
        let extra = [CommandTarget {
            command: command.clone(),
            name: "Reddit".into(),
            icon: b"",
        }];
        prefs
            .set("omnibox.move_to_group_prefix", PrefValue::Str("gg".into()))
            .unwrap();
        let results = suggest_panel_commands("gg reddit", &prefs, &extra);
        assert_eq!(results[0].0, command);
        prefs
            .set("omnibox.move_to_group", PrefValue::Bool(false))
            .unwrap();
        assert!(suggest_panel_commands("gg reddit", &prefs, &extra).is_empty());
    }

    fn group_targets(names: &[&str]) -> Vec<CommandTarget> {
        let targets = names.iter().zip(60..).map(|(name, id)| CommandTarget {
            command: PanelCommand::MoveToGroup(id),
            name: (*name).into(),
            icon: b"",
        });
        targets.collect()
    }

    fn titles(query: &str, prefs: &Prefs, extra: &[CommandTarget]) -> Vec<String> {
        let results = suggest_panel_commands(query, prefs, extra);
        results.into_iter().map(|(_, title, _)| title).collect()
    }

    #[test]
    fn exact_names_rank_before_prefixes_substrings_and_scattered_letters() {
        let dir = tempfile::tempdir().unwrap();
        let prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        let extra = group_targets(&["The alpha beta", "Old tabs", "Tabs archive", "Tab"]);
        assert_eq!(
            titles("tab", &prefs, &extra),
            [
                "Move tab to group: Tab",
                #[cfg(feature = "panels")]
                "Move tab to panel: Tabs",
                #[cfg(feature = "panels")]
                "Switch to panel: Tabs",
                "Move tab to group: Tabs archive",
                "Move tab to group: Old tabs",
                "Move tab to group: The alpha beta",
            ]
        );
        assert!(titles("", &prefs, &extra).is_empty());
    }

    #[cfg(feature = "panels")]
    #[test]
    fn a_typed_prefix_outranks_a_closer_match_without_one() {
        let dir = tempfile::tempdir().unwrap();
        let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
        prefs
            .set("omnibox.move_to_panel_prefix", PrefValue::Str(" M ".into()))
            .unwrap();
        let extra = group_targets(&["M re"]);
        assert_eq!(
            titles("m re", &prefs, &extra),
            ["Move tab to panel: Reddit", "Move tab to group: M re"]
        );
    }
}
