use gpui_kit::*;

use super::layout::{MenuPath, layout_rows};
use super::{Choice, FolderAction, View};
use crate::bookmarks::{BookmarkId, Drop, OTHER};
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

fn bookmark_panel_action(
    key: &str,
    panel: Option<&AuxiliaryPanel>,
) -> Option<(&'static str, Action)> {
    Some(match key {
        "collapse" if panel.is_none_or(|panel| !panel.recent) => {
            ("Collapse all folders", Action::Collapse)
        }
        "unload" => ("Unload panel type", Action::Unload),
        "settings" => ("Panel settings", Action::Settings),
        "sidebar_settings" => ("Settings in sidebar", Action::SidebarSettings),
        "paste" => ("Paste bookmarks", Action::Paste),
        "edit_layout" => ("Edit menu layout", Action::EditLayout),
        _ => return configured_bookmark_panel_action(key, panel?),
    })
}

fn configured_bookmark_panel_action(
    key: &str,
    panel: &AuxiliaryPanel,
) -> Option<(&'static str, Action)> {
    let rooted = panel.root.is_some();
    Some(match key {
        "switch_view" => {
            let label = if panel.recent {
                "Switch to tree view"
            } else {
                "Switch to recent view"
            };
            (label, Action::SwitchView)
        }
        "choose_root" => ("Choose root folder…", Action::ChooseRoot),
        "all_folders" if rooted => ("Use all bookmark folders", Action::AllFolders),
        "auto_convert" if rooted => (auto_convert_label(panel.auto_convert), Action::AutoConvert),
        "convert_tabs" if rooted => ("Convert to tabs panel", Action::Convert),
        "hide" => ("Hide panel", Action::Hide),
        "remove" => ("Remove panel", Action::Remove),
        _ => return None,
    })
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
        let items = layout_rows(&entries, path, Action::Submenu, |id| {
            bookmark_panel_action(id, panel)
        });
        let choices = items
            .into_iter()
            .map(|row| row.map(|action| Choice::Auxiliary(id, action)));
        self.bookmark_menu_keyboard()
            .render_rows("auxiliary-bookmark-menu-rows", choices, cx)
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
            Action::Settings | Action::SidebarSettings if id.is_none() => {
                self.create_auxiliary_panel_popup(AuxiliaryPanelKind::Bookmarks, window, cx)
            }
            action => {
                if let Some(id) = id {
                    self.run_configured_auxiliary_menu(id, action, window, cx);
                }
            }
        }
    }

    fn run_configured_auxiliary_menu(
        &mut self,
        id: PanelId,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(panel) = self.auxiliary_panel(id) else {
            return;
        };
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
            Action::Settings | Action::SidebarSettings => {
                self.edit_auxiliary_panel_popup(id, window, cx)
            }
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
