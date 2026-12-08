use gpui_kit::*;

use super::icons;
use super::layout::{MenuItem, MenuPath, layout_rows};
use super::{Choice, FolderAction, View};
use crate::bookmarks::{BookmarkId, Drop, OTHER};
use crate::browser::panel_manager::PanelSettingsTarget;
use crate::browser::sidebar_search::Destination;
use crate::browser::{Browser, SidebarView};
use crate::panel_layout::{AuxiliaryPanel, AuxiliaryPanelKind};
use crate::prefs::menu::{BOOKMARK_PANEL_DEFAULT, BOOKMARK_PANEL_LAYOUT, LayoutEntry, read_layout};
use crate::tabs::PanelId;

fn auto_convert_label(enabled: bool) -> &'static str {
    if enabled {
        "Disable auto-convert"
    } else {
        "Enable auto-convert"
    }
}

#[derive(Clone, Copy)]
pub(super) enum Action {
    Submenu(MenuPath),
    Collapse,
    SwitchView,
    Convert,
    ChooseRoot,
    AllFolders,
    AutoConvert,
    Unload,
    Settings,
    SidebarSettings,
    EditLayout,
    Hide,
    Remove,
    Paste,
}

fn bookmark_panel_action(key: &str, panel: Option<&AuxiliaryPanel>) -> Option<MenuItem<Action>> {
    let item = match key {
        "collapse" => Action::Collapse
            .row("Collapse all folders", icons::COLLAPSE)
            .enabled(panel.is_none_or(|panel| !panel.recent)),
        "unload" => Action::Unload.row("Unload panel type", icons::UNLOAD),
        "settings" => Action::Settings.row("Panel settings", icons::SETTINGS),
        "sidebar_settings" => Action::SidebarSettings.row("Settings in sidebar", icons::SETTINGS),
        "paste" => Action::Paste.row("Paste bookmarks", icons::CLIPBOARD),
        "edit_layout" => Action::EditLayout.row("Edit menu layout", icons::SETTINGS),
        _ => return configured_bookmark_panel_action(key, panel?),
    };
    Some(item)
}

fn configured_bookmark_panel_action(key: &str, panel: &AuxiliaryPanel) -> Option<MenuItem<Action>> {
    let rooted = panel.root.is_some();
    Some(match key {
        "switch_view" if panel.recent => Action::SwitchView.row("Switch to tree view", icons::TREE),
        "switch_view" => Action::SwitchView.row("Switch to recent view", icons::CLOCK),
        "choose_root" => Action::ChooseRoot.row("Choose root folder…", icons::FOLDER),
        "all_folders" => Action::AllFolders
            .row("Use all bookmark folders", icons::BOOKMARKS)
            .enabled(rooted),
        "auto_convert" => Action::AutoConvert
            .row(auto_convert_label(panel.auto_convert), icons::RELOAD)
            .enabled(rooted),
        "convert_tabs" => Action::Convert
            .row("Convert to tabs panel", icons::TABS)
            .enabled(rooted),
        "hide" => Action::Hide.row("Hide panel", icons::COLLAPSE),
        "remove" => Action::Remove.row("Remove panel", icons::TRASH),
        _ => return None,
    })
}

impl Action {
    pub(super) fn for_click(self, alt: bool) -> Self {
        match self {
            Self::Settings if alt => Self::SidebarSettings,
            Self::SidebarSettings if alt => Self::Settings,
            action => action,
        }
    }

    fn row(self, label: &'static str, icon: &'static [u8]) -> MenuItem<Self> {
        MenuItem::new(label, self).with_icon(Some(icon))
    }
}

impl Browser {
    pub(in crate::browser) fn open_bookmarks_panel_menu(
        &mut self,
        origin: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = self.current_bookmarks_auxiliary().map(|panel| panel.id);
        if let Some(panel) = panel {
            self.open_auxiliary_panel_menu(panel, origin, window, cx);
        } else {
            self.show_bookmark_popup(
                origin,
                View::AuxiliaryMenu(None, MenuPath::default()),
                window,
                cx,
            );
        }
    }

    pub(in crate::browser) fn open_auxiliary_panel_menu(
        &mut self,
        id: PanelId,
        origin: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_bookmarks_loaded(cx);
        self.show_bookmark_popup(
            origin,
            View::AuxiliaryMenu(Some(id), MenuPath::default()),
            window,
            cx,
        );
    }

    pub(super) fn render_auxiliary_bookmark_menu(
        &self,
        id: Option<PanelId>,
        path: MenuPath,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let prefs = self.prefs.borrow();
        let panel = id.and_then(|id| prefs.panel_layout().find_auxiliary(id));
        let input = prefs.str(BOOKMARK_PANEL_LAYOUT);
        let mut entries =
            read_layout(BOOKMARK_PANEL_LAYOUT, input).expect("validated bookmark panel layout");
        if input == BOOKMARK_PANEL_DEFAULT && prefs.bool("bookmarks.menuPaste") {
            entries.push(LayoutEntry::Action("paste".into()));
        }
        let items = layout_rows(
            &entries,
            path,
            Action::Submenu,
            |id| bookmark_panel_action(id, panel),
            prefs.bool("menu.show_disabled"),
        );
        let choices = items
            .into_iter()
            .map(|row| row.map(|action| Choice::Auxiliary(id, action)));
        self.bookmark_menu_keyboard().render_rows(
            "auxiliary-bookmark-menu-rows",
            choices,
            prefs.bool("menu.show_icons"),
            cx,
        )
    }

    pub(super) fn run_auxiliary_bookmark_menu(
        &mut self,
        id: Option<PanelId>,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Action::Submenu(path) = action {
            if let Some(origin) = self.bookmarks.popup.as_ref().map(|popup| popup.origin) {
                self.show_bookmark_popup(origin, View::AuxiliaryMenu(id, path), window, cx);
            }
            return;
        }
        self.close_bookmark_popup(window, cx);
        match action {
            Action::EditLayout => self.edit_menu_layout(BOOKMARK_PANEL_LAYOUT, window, cx),
            Action::Collapse => self.collapse_bookmark_folders(cx),
            Action::Paste => {
                let root = match id {
                    Some(id) => self.auxiliary_panel(id).and_then(|panel| panel.root),
                    None => self.bookmarks_view_root(),
                };
                self.paste_bookmarks(Drop::Inside(root.unwrap_or(OTHER)), window, cx);
            }
            Action::Unload => self.unload_auxiliary_bookmark_view(id, window, cx),
            Action::Settings => self.open_bookmark_panel_settings(id, window, cx),
            Action::SidebarSettings if id.is_none() => {
                self.create_auxiliary_panel_popup(AuxiliaryPanelKind::Bookmarks, window, cx)
            }
            action => self.run_configured_auxiliary_menu(id, action, window, cx),
        }
    }

    fn open_bookmark_panel_settings(
        &mut self,
        id: Option<PanelId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = id.map_or(
            PanelSettingsTarget::NewBookmarks,
            PanelSettingsTarget::Auxiliary,
        );
        self.open_panel_settings_window(target, window, cx);
    }

    fn run_configured_auxiliary_menu(
        &mut self,
        id: Option<PanelId>,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = id.and_then(|id| self.auxiliary_panel(id)) else {
            return;
        };
        let id = panel.id;
        match action {
            Action::SwitchView => {
                self.change_auxiliary_panel(panel, |panel| panel.recent = !panel.recent, window, cx)
            }
            Action::ChooseRoot => self.show_bookmark_folder_picker(
                FolderAction::SetPanelRoot(id),
                panel.root.unwrap_or(OTHER),
                window,
                cx,
            ),
            Action::AllFolders => self.set_bookmark_panel_root(id, None, window, cx),
            Action::AutoConvert => self.change_auxiliary_panel(
                panel,
                |panel| panel.auto_convert = !panel.auto_convert,
                window,
                cx,
            ),
            Action::Convert => {
                if let Err(error) = self.convert_bookmarks_panel_to_tabs(panel, true, window, cx) {
                    self.show_bookmark_error(error, window, cx);
                }
            }
            Action::SidebarSettings => self.edit_auxiliary_panel_popup(id, window, cx),
            Action::Hide => self.hide_auxiliary_bookmark_panel(id, window, cx),
            Action::Remove => self.remove_auxiliary_panel(id, window, cx),
            _ => unreachable!("not an action for a configured panel"),
        }
    }

    fn hide_auxiliary_bookmark_panel(
        &mut self,
        id: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.set_auxiliary_panel_hidden(id, true, cx);
        if self.active_auxiliary == Some(id) {
            self.active_auxiliary = None;
            self.show_sidebar_view(SidebarView::Tabs, window, cx);
        }
    }

    pub(super) fn set_bookmark_panel_root(
        &mut self,
        id: PanelId,
        root: Option<BookmarkId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(panel) = self.auxiliary_panel(id) {
            self.change_auxiliary_panel(
                panel,
                |panel| {
                    panel.root = root;
                    if root.is_none() {
                        panel.auto_convert = false;
                    }
                },
                window,
                cx,
            );
        }
    }

    fn change_auxiliary_panel(
        &mut self,
        mut panel: crate::panel_layout::AuxiliaryPanel,
        change: impl FnOnce(&mut crate::panel_layout::AuxiliaryPanel),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        change(&mut panel);
        match self.save_auxiliary_panel(panel, cx) {
            Ok(id) => self.select_auxiliary_panel(id, window, cx),
            Err(error) => self.show_bookmark_error(error, window, cx),
        }
    }

    fn unload_auxiliary_bookmark_view(
        &mut self,
        id: Option<PanelId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let bookmarks = id
            .and_then(|id| {
                self.prefs
                    .borrow()
                    .panel_layout()
                    .find_auxiliary(id)
                    .map(|panel| panel.kind)
            })
            .is_none_or(|kind| kind == AuxiliaryPanelKind::Bookmarks);
        if bookmarks {
            self.unload_bookmark_view();
        }
        let destination = if bookmarks {
            Destination::Bookmarks
        } else {
            Destination::History
        };
        if self.sidebar_destination() == destination {
            self.active_auxiliary = None;
            self.show_sidebar_view(SidebarView::Tabs, window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::bookmark_panel_action;
    use crate::bookmarks::OTHER;
    use crate::panel_layout::{AuxiliaryPanel, AuxiliaryPanelKind};

    const KEYS: [&str; 13] = [
        "collapse",
        "unload",
        "settings",
        "sidebar_settings",
        "paste",
        "edit_layout",
        "switch_view",
        "choose_root",
        "all_folders",
        "auto_convert",
        "convert_tabs",
        "hide",
        "remove",
    ];

    /// Each available row as its label, marked with `!` when disabled.
    fn rows(panel: Option<&AuxiliaryPanel>) -> Vec<String> {
        KEYS.iter()
            .chain(&["unknown"])
            .filter_map(|key| bookmark_panel_action(key, panel))
            .map(|item| {
                let mark = if item.action.is_some() { "" } else { "!" };
                format!("{mark}{}", item.label)
            })
            .collect()
    }

    #[test]
    fn alt_click_swaps_the_two_settings_actions_only() {
        use super::Action;
        let after_click = |action: Action, alt| match action.for_click(alt) {
            Action::Settings => "settings",
            Action::SidebarSettings => "sidebar",
            Action::Unload => "unload",
            _ => "other",
        };
        assert_eq!(after_click(Action::Settings, false), "settings");
        assert_eq!(after_click(Action::Settings, true), "sidebar");
        assert_eq!(after_click(Action::SidebarSettings, false), "sidebar");
        assert_eq!(after_click(Action::SidebarSettings, true), "settings");
        assert_eq!(after_click(Action::Unload, true), "unload");
    }

    #[test]
    fn panel_menu_rows_follow_the_panel_view_and_root() {
        let common = [
            "Unload panel type",
            "Panel settings",
            "Settings in sidebar",
            "Paste bookmarks",
            "Edit menu layout",
        ];
        let mut unconfigured = vec!["Collapse all folders"];
        unconfigured.extend(common);
        assert_eq!(rows(None), unconfigured);

        let mut recent = AuxiliaryPanel::new(AuxiliaryPanelKind::Bookmarks);
        recent.recent = true;
        let mut expected = vec!["!Collapse all folders"];
        expected.extend(common);
        expected.extend([
            "Switch to tree view",
            "Choose root folder…",
            "!Use all bookmark folders",
            "!Enable auto-convert",
            "!Convert to tabs panel",
            "Hide panel",
            "Remove panel",
        ]);
        assert_eq!(rows(Some(&recent)), expected);

        let mut rooted = AuxiliaryPanel::new(AuxiliaryPanelKind::Bookmarks);
        rooted.root = Some(OTHER);
        rooted.auto_convert = true;
        let mut expected = vec!["Collapse all folders"];
        expected.extend(common);
        expected.extend([
            "Switch to recent view",
            "Choose root folder…",
            "Use all bookmark folders",
            "Disable auto-convert",
            "Convert to tabs panel",
            "Hide panel",
            "Remove panel",
        ]);
        assert_eq!(rows(Some(&rooted)), expected);
    }
}
