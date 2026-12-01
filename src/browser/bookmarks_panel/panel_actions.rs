use anyhow::{Result, anyhow, ensure};
use gpui_kit::{Context, Window};

use super::Browser;
use super::opening::OpenTabs;
use crate::bookmarks::{BookmarkId, Kind, OTHER};
use crate::browser::bookmark_menu::FolderAction;
use crate::containers::ContainerColor;
use crate::panel_layout::{AuxiliaryPanel, AuxiliaryPanelKind, Panel, PanelIcon};
use crate::tabs::{PanelId, Placement};

#[derive(Clone, Copy)]
pub(in crate::browser) struct SaveBookmarkPanel {
    pub panel: PanelId,
    pub convert: bool,
}

impl Browser {
    pub(in crate::browser) fn start_save_bookmark_panel(
        &mut self,
        request: SaveBookmarkPanel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_bookmarks_loaded(cx);
        if self.linked_bookmark_folder(request.panel).is_some() {
            self.save_bookmark_panel(request, OTHER, window, cx);
        } else {
            self.show_bookmark_folder_picker(FolderAction::SavePanel(request), OTHER, window, cx);
        }
    }

    pub(in crate::browser) fn save_bookmark_panel(
        &mut self,
        request: SaveBookmarkPanel,
        parent: BookmarkId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.persist_panel_bookmarks(request.panel, parent, cx) {
            Ok((folder, unused)) => {
                self.handle_unused_bookmarks(request, folder, unused, window, cx)
            }
            Err(error) => self.show_bookmark_error(error, window, cx),
        }
    }

    fn persist_panel_bookmarks(
        &mut self,
        panel: PanelId,
        parent: BookmarkId,
        cx: &mut Context<Self>,
    ) -> Result<(BookmarkId, Vec<BookmarkId>)> {
        ensure!(self.panel_exists(panel), "tab panel no longer exists");
        let ids = self.tree.panel_tab_ids(panel, true);
        let entries = self.bookmark_entries(&ids);
        let title = self.panel(panel).name.clone();
        let linked = self.linked_bookmark_folder(panel);
        let added = chrono::Utc::now().timestamp_micros();
        let (folder, unused) = self.save_bookmark_change(
            |tree| {
                let folder = match linked {
                    Some(folder) => folder,
                    None => tree.insert(parent, Kind::Folder, title, None, added)?,
                };
                let unused = tree.refresh_saved(folder, &entries, added)?;
                Ok((folder, unused))
            },
            cx,
        )?;
        self.persist_linked_bookmark_folder(panel, Some(folder), cx)?;
        Ok((folder, unused))
    }

    fn linked_bookmark_folder(&self, panel: PanelId) -> Option<BookmarkId> {
        let prefs = self.prefs.borrow();
        let folder = prefs.panel_layout().find(panel)?.linked_bookmark_folder?;
        self.bookmarks
            .tree
            .node(folder)
            .filter(|node| node.kind == Kind::Folder)
            .map(|node| node.id)
    }

    pub(in crate::browser) fn choose_linked_bookmark_folder(
        &mut self,
        panel: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_bookmarks_loaded(cx);
        let folder = self.linked_bookmark_folder(panel).unwrap_or(OTHER);
        self.show_bookmark_folder_picker(FolderAction::LinkTabPanel(panel), folder, window, cx);
    }

    pub(in crate::browser) fn link_bookmark_folder(
        &mut self,
        panel: PanelId,
        folder: Option<BookmarkId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.persist_linked_bookmark_folder(panel, folder, cx) {
            self.show_bookmark_error(error, window, cx);
        }
    }

    fn persist_linked_bookmark_folder(
        &self,
        panel: PanelId,
        folder: Option<BookmarkId>,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(self.panel_exists(panel), "tab panel no longer exists");
        let mut spec = self.panel(panel).clone();
        if spec.linked_bookmark_folder == folder {
            return Ok(());
        }
        spec.linked_bookmark_folder = folder;
        self.prefs
            .borrow_mut()
            .save_panel_definition(spec)
            .map_err(|error| anyhow!(error))?;
        cx.refresh_windows();
        Ok(())
    }

    fn handle_unused_bookmarks(
        &mut self,
        request: SaveBookmarkPanel,
        folder: BookmarkId,
        unused: Vec<BookmarkId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let policy = self
            .prefs
            .borrow()
            .str("bookmarks.oldBookmarksAfterSave")
            .to_owned();
        if !unused.is_empty() && policy == "ask" {
            self.confirm_unused_bookmarks(request, folder, unused, window, cx);
            return;
        }
        let remove = if policy == "del" { &unused[..] } else { &[] };
        self.finish_bookmark_panel_save(request, folder, remove, window, cx);
    }

    pub(in crate::browser) fn finish_bookmark_panel_save(
        &mut self,
        request: SaveBookmarkPanel,
        folder: BookmarkId,
        remove: &[BookmarkId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !remove.is_empty()
            && let Err(error) = self.save_bookmark_change(|tree| tree.delete_selected(remove), cx)
        {
            self.show_bookmark_error(error, window, cx);
            return;
        }
        if request.convert
            && let Err(error) = self.convert_saved_panel(request.panel, folder, window, cx)
        {
            self.show_bookmark_error(error, window, cx);
        }
    }

    fn convert_saved_panel(
        &mut self,
        source: PanelId,
        root: BookmarkId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(
            self.panel_ids().len() > 1,
            "cannot convert the last tabs panel"
        );
        let panel = self.panel(source).clone();
        let icon = if panel.icon == PanelIcon::Tabs {
            PanelIcon::Books
        } else {
            panel.icon
        };
        let destination = self.save_auxiliary_panel(
            bookmarks_panel_definition(panel.name, icon, panel.color, root, true),
            cx,
        )?;
        self.remove_panel(source, None, window, cx)
            .map_err(|error| anyhow!(error))?;
        self.select_auxiliary_panel(destination, window, cx);
        Ok(())
    }

    pub(in crate::browser) fn start_restore_bookmark_panel(
        &mut self,
        panel: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_bookmarks_loaded(cx);
        if let Some(folder) = self.linked_bookmark_folder(panel) {
            self.restore_bookmark_panel(panel, folder, window, cx);
        } else {
            self.show_bookmark_folder_picker(FolderAction::RestorePanel(panel), OTHER, window, cx);
        }
    }

    pub(in crate::browser) fn restore_bookmark_panel(
        &mut self,
        panel: PanelId,
        folder: BookmarkId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(error) = self.restore_bookmark_panel_tabs(panel, folder, window, cx) {
            self.show_bookmark_error(error, window, cx);
        }
    }

    fn restore_bookmark_panel_tabs(
        &mut self,
        panel: PanelId,
        folder: BookmarkId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        ensure!(self.panel_exists(panel), "tab panel no longer exists");
        let ids = self.folder_bookmarks_to_open(folder);
        ensure!(!ids.is_empty(), "bookmark folder has no pages");
        let tabs = self.bookmark_tab_plan(&ids);
        let container = self.panel_default_container(panel);
        let destination = OpenTabs {
            panel,
            placement: Placement::PanelEnd,
            activate: true,
            container,
        };
        self.select_panel(panel, window, cx);
        self.open_bookmark_tabs(&tabs, destination, window, cx)
            .ok_or_else(|| anyhow!("could not restore the bookmark folder"))?;
        self.persist_linked_bookmark_folder(panel, Some(folder), cx)
    }

    fn folder_bookmarks_to_open(&self, folder: BookmarkId) -> Vec<BookmarkId> {
        let children = self.bookmarks.tree.children(folder);
        if self.bookmarks.tree.is_folder_parent_page(folder) {
            return vec![folder];
        }
        children.into_iter().map(|node| node.id).collect()
    }

    pub(in crate::browser) fn open_folder_as_bookmarks_panel(
        &mut self,
        root: BookmarkId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(folder) = self
            .bookmarks
            .tree
            .node(root)
            .filter(|node| node.kind == Kind::Folder)
        else {
            return;
        };
        let panel = bookmarks_panel_definition(
            folder.title.clone(),
            PanelIcon::Books,
            ContainerColor::Toolbar,
            root,
            false,
        );
        match self.save_auxiliary_panel(panel, cx) {
            Ok(id) => self.select_auxiliary_panel(id, window, cx),
            Err(error) => self.show_bookmark_error(error, window, cx),
        }
    }

    pub(in crate::browser) fn open_folder_as_tabs_panel(
        &mut self,
        root: BookmarkId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(folder) = self
            .bookmarks
            .tree
            .node(root)
            .filter(|node| node.kind == Kind::Folder)
        else {
            return;
        };
        let panel = Panel {
            name: folder.title.clone(),
            linked_bookmark_folder: Some(root),
            ..Panel::default()
        };
        if let Err(error) = self.create_tabs_from_bookmark_folder(panel, root, window, cx) {
            self.show_bookmark_error(error, window, cx);
        }
    }

    pub(in crate::browser) fn convert_bookmarks_panel_to_tabs(
        &mut self,
        source: AuxiliaryPanel,
        open: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<PanelId> {
        let root = source
            .root
            .ok_or_else(|| anyhow!("choose a bookmark root folder before converting this panel"))?;
        ensure!(
            self.bookmarks.tree.node(root).is_some(),
            "bookmark root folder no longer exists"
        );
        let icon = if source.icon == PanelIcon::Books {
            PanelIcon::Tabs
        } else {
            source.icon
        };
        let panel = Panel {
            name: source.name,
            icon,
            color: source.color,
            linked_bookmark_folder: Some(root),
            ..Panel::default()
        };
        let destination = if open {
            self.create_tabs_from_bookmark_folder(panel, root, window, cx)?
        } else {
            self.insert_bookmark_tabs_panel(panel, cx)?
        };
        self.remove_auxiliary_panel(source.id, window, cx);
        self.select_panel(destination, window, cx);
        Ok(destination)
    }

    fn create_tabs_from_bookmark_folder(
        &mut self,
        panel: Panel,
        root: BookmarkId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<PanelId> {
        let destination = self.insert_bookmark_tabs_panel(panel, cx)?;
        if self.folder_bookmarks_to_open(root).is_empty() {
            self.select_panel(destination, window, cx);
        } else {
            self.restore_bookmark_panel_tabs(destination, root, window, cx)?;
        }
        Ok(destination)
    }

    pub(in crate::browser) fn open_bookmarks_in_new_tab_panel(
        &mut self,
        ids: &[BookmarkId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let tabs = self.bookmark_tab_plan(ids);
        if tabs.is_empty() {
            return;
        }
        let panel = Panel {
            name: "Tabs".into(),
            ..Panel::default()
        };
        match self.insert_bookmark_tabs_panel(panel, cx) {
            Ok(panel) => {
                self.select_panel(panel, window, cx);
                let destination = OpenTabs {
                    panel,
                    placement: Placement::PanelStart,
                    activate: true,
                    container: None,
                };
                self.open_bookmark_tabs(&tabs, destination, window, cx);
            }
            Err(error) => self.show_bookmark_error(error, window, cx),
        }
    }

    fn insert_bookmark_tabs_panel(&self, panel: Panel, cx: &mut Context<Self>) -> Result<PanelId> {
        let mut layout = self.prefs.borrow().panel_layout().clone();
        let id = layout.insert(panel);
        self.prefs
            .borrow_mut()
            .save_panel_layout(layout)
            .map_err(|error| anyhow!(error))?;
        cx.refresh_windows();
        Ok(id)
    }
}

fn bookmarks_panel_definition(
    name: String,
    icon: PanelIcon,
    color: ContainerColor,
    root: BookmarkId,
    auto_convert: bool,
) -> AuxiliaryPanel {
    AuxiliaryPanel {
        id: PanelId::MAX,
        kind: AuxiliaryPanelKind::Bookmarks,
        name,
        icon,
        color,
        root: Some(root),
        recent: false,
        auto_convert,
        hidden: false,
    }
}
