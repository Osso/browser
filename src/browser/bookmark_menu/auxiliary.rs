use gpui_kit::component::v_flex;
use gpui_kit::*;

use super::{Choice, FolderAction, POPUP_MAX_HEIGHT, View};
use crate::bookmarks::{BookmarkId, Drop, OTHER};
use crate::browser::sidebar_search::Destination;
use crate::browser::style::scaled_px;
use crate::browser::{Browser, SidebarView};
use crate::panel_layout::AuxiliaryPanelKind;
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
    Collapse,
    SwitchView,
    Convert,
    ChooseRoot,
    AllFolders,
    AutoConvert,
    Unload,
    Settings,
    Hide,
    Remove,
    Paste,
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
            self.show_bookmark_popup(origin, View::AuxiliaryMenu(None), window, cx);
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
        self.show_bookmark_popup(origin, View::AuxiliaryMenu(Some(id)), window, cx);
    }

    pub(super) fn render_auxiliary_bookmark_menu(
        &self,
        id: Option<PanelId>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let prefs = self.prefs.borrow();
        let panel = id.and_then(|id| prefs.panel_layout().find_auxiliary(id));
        let bookmarks = panel.is_none_or(|panel| panel.kind == AuxiliaryPanelKind::Bookmarks);
        let mut items = Vec::new();
        if bookmarks {
            items.extend(self.bookmark_panel_items(panel, prefs.bool("bookmarks.menuPaste")));
        }
        items.push(("Unload panel type", Action::Unload));
        items.push(("Panel settings", Action::Settings));
        if panel.is_some() {
            items.push(("Hide panel", Action::Hide));
            items.push(("Remove panel", Action::Remove));
        }
        let keyboard = self.bookmark_menu_keyboard();
        keyboard.register(
            items
                .iter()
                .map(|(_, action)| Choice::Auxiliary(id, *action)),
        );
        v_flex()
            .id("auxiliary-bookmark-menu-rows")
            .max_h(scaled_px(POPUP_MAX_HEIGHT - 10.))
            .overflow_y_scroll()
            .track_scroll(&keyboard.scroll)
            .children(
                items
                    .into_iter()
                    .enumerate()
                    .map(|(index, (label, action))| {
                        keyboard.button(index, label, Choice::Auxiliary(id, action), cx)
                    }),
            )
            .into_any_element()
    }

    fn bookmark_panel_items(
        &self,
        panel: Option<&crate::panel_layout::AuxiliaryPanel>,
        paste: bool,
    ) -> Vec<(&'static str, Action)> {
        let mut items = Vec::new();
        let recent = panel.is_some_and(|panel| panel.recent);
        if !recent {
            items.push(("Collapse all folders", Action::Collapse));
        }
        if panel.is_some() {
            let label = if recent {
                "Switch to tree view"
            } else {
                "Switch to recent view"
            };
            items.push((label, Action::SwitchView));
        }
        if let Some(panel) = panel {
            items.push(("Choose root folder…", Action::ChooseRoot));
            if panel.root.is_some() {
                items.push(("Use all bookmark folders", Action::AllFolders));
                items.push(("Convert to tabs panel", Action::Convert));
                items.push((auto_convert_label(panel.auto_convert), Action::AutoConvert));
            }
        }
        if paste {
            items.push(("Paste bookmarks", Action::Paste));
        }
        items
    }

    pub(super) fn run_auxiliary_bookmark_menu(
        &mut self,
        id: Option<PanelId>,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_bookmark_popup(window, cx);
        match action {
            Action::Collapse => self.collapse_bookmark_folders(cx),
            Action::Paste => self.paste_bookmarks(
                Drop::Inside(self.bookmarks_view_root().unwrap_or(OTHER)),
                window,
                cx,
            ),
            Action::Unload => self.unload_auxiliary_bookmark_view(id, window, cx),
            Action::Settings if id.is_none() => {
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
            Action::Settings => self.edit_auxiliary_panel_popup(id, window, cx),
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
