use anyhow::{Result, anyhow, ensure};
use gpui_kit::{Context, Window};

use super::Browser;
use super::opening::OpenTabs;
use crate::bookmarks::{BookmarkFolds, BookmarkId, BookmarkViewKey, Bookmarks, Kind, OTHER};
use crate::browser::bookmark_menu::FolderAction;
use crate::containers::ContainerColor;
use crate::panel_layout::{
    AuxiliaryPanel, AuxiliaryPanelKind, BookmarkViewSettings, Panel, PanelIcon,
};
use crate::tabs::{PanelId, Placement};

#[derive(Clone, Copy)]
pub(in crate::browser) struct SaveBookmarkPanel {
    pub panel: PanelId,
    pub convert: bool,
    pub hide: bool,
    pub choose_location: bool,
}

impl Browser {
    pub(in crate::browser) fn convert_middle_clicked_tabs_panel(
        &mut self,
        panel: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let hide = match self.prefs.borrow().str("mouse.navTabsPanelMidClickAction") {
            "convert" => false,
            "conv_hide" => true,
            _ => return false,
        };
        self.start_save_bookmark_panel(
            SaveBookmarkPanel {
                panel,
                convert: true,
                hide,
                choose_location: false,
            },
            window,
            cx,
        );
        true
    }

    pub(in crate::browser) fn convert_middle_clicked_bookmarks(
        &mut self,
        id: Option<PanelId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self
            .prefs
            .borrow()
            .str("mouse.navBookmarksPanelMidClickAction")
            != "convert"
        {
            return;
        }
        self.ensure_bookmarks_loaded(cx);
        self.hidden_panels_open = false;
        let result = match id.and_then(|id| self.auxiliary_panel(id)) {
            Some(panel) => self.convert_bookmarks_panel_to_tabs(panel, true, window, cx),
            None => self.open_launcher_folder_as_tabs(window, cx),
        };
        if let Err(error) = result {
            self.show_bookmark_error(error, window, cx);
        }
    }

    fn open_launcher_folder_as_tabs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<PanelId> {
        let root = self
            .linked_bookmark_folder(self.active_panel)
            .unwrap_or(OTHER);
        let folder = self
            .bookmarks
            .tree
            .node(root)
            .ok_or_else(|| anyhow!("bookmark folder no longer exists"))?;
        let panel = Panel {
            name: folder.title.clone(),
            linked_bookmark_folder: Some(root),
            ..Panel::default()
        };
        self.create_tabs_from_bookmark_folder(panel, root, window, cx)
    }

    pub(in crate::browser) fn start_save_bookmark_panel(
        &mut self,
        request: SaveBookmarkPanel,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_bookmarks_loaded(cx);
        let linked = self.linked_bookmark_folder(request.panel);
        let target = linked.unwrap_or(OTHER);
        if linked.is_some() && !request.choose_location {
            self.save_bookmark_panel(request, target, None, window, cx);
        } else {
            self.show_bookmark_folder_picker(FolderAction::SavePanel(request), target, window, cx);
        }
    }

    pub(in crate::browser) fn save_bookmark_panel(
        &mut self,
        request: SaveBookmarkPanel,
        parent: BookmarkId,
        name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match self.persist_panel_bookmarks(request, parent, name, cx) {
            Ok((folder, unused)) => {
                self.handle_unused_bookmarks(request, folder, unused, window, cx)
            }
            Err(error) => self.show_bookmark_error(error, window, cx),
        }
    }

    fn persist_panel_bookmarks(
        &mut self,
        request: SaveBookmarkPanel,
        parent: BookmarkId,
        name: Option<String>,
        cx: &mut Context<Self>,
    ) -> Result<(BookmarkId, Vec<BookmarkId>)> {
        let panel = request.panel;
        ensure!(self.panel_exists(panel), "tab panel no longer exists");
        let ids = self.tree.panel_tab_ids(panel, true);
        let entries = self.bookmark_entries(&ids);
        let title = name
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| self.panel(panel).name.clone());
        let linked = self
            .linked_bookmark_folder(panel)
            .filter(|&linked| !request.choose_location || parent == linked);
        let added = chrono::Utc::now().timestamp_micros();
        let (folder, unused) = self.save_bookmark_change(
            |tree| {
                let folder = match linked {
                    Some(folder) => {
                        if tree.node(folder).is_some_and(|node| node.parent.is_some()) {
                            tree.edit(folder, title, None)?;
                        }
                        folder
                    }
                    None => tree.insert(parent, Kind::Folder, title, None, added)?,
                };
                let unused = tree.refresh_saved(folder, &entries, added)?;
                apply_saved_bookmark_folds(tree, folder, panel);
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
            && let Err(error) =
                self.convert_saved_panel(request.panel, folder, request.hide, window, cx)
        {
            self.show_bookmark_error(error, window, cx);
        }
    }

    fn convert_saved_panel(
        &mut self,
        source: PanelId,
        root: BookmarkId,
        hide: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let layout = self.prefs.borrow().panel_layout().clone();
        // Converting the last ordinary panel first adds a replacement, so Agent is never alone.
        if layout.find(source).is_some_and(|panel| !panel.agent) && !layout.can_remove(source) {
            self.insert_bookmark_tabs_panel(Panel::default(), cx)?;
        }
        let panel = self.panel(source).clone();
        let icon = if panel.icon == PanelIcon::Tabs {
            PanelIcon::Books
        } else {
            panel.icon
        };
        let mut bookmarks = bookmarks_panel_definition(panel.name, icon, panel.color, root, true);
        bookmarks.hidden = hide;
        if let Some(settings) = panel.bookmark_view {
            bookmarks.recent = settings.recent;
            bookmarks.auto_convert = settings.auto_convert;
        }
        let was_active = self.active_panel == source;
        let mut layout = self.prefs.borrow().panel_layout().clone();
        layout
            .replace_tabs_with_bookmarks(source, bookmarks)
            .map_err(anyhow::Error::msg)?;
        self.remove_panel_with_layout(source, None, layout, window, cx)
            .map_err(anyhow::Error::msg)?;
        if was_active && !hide {
            self.select_auxiliary_panel(source, window, cx);
        }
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
        self.select_panel(panel, window, cx);
        self.restore_linked_panel_tabs(panel, &tabs, window, cx)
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
        self.show_auxiliary_editor(panel, window, cx);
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
        self.create_tab_panel_from_bookmarks_popup(panel, root, window, cx);
    }

    pub(in crate::browser) fn open_bookmark_folder_directly_as_tabs(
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
        let id = match self.insert_bookmark_tabs_panel(panel, cx) {
            Ok(id) => id,
            Err(error) => {
                self.show_bookmark_error(error, window, cx);
                return;
            }
        };
        let ids = self.folder_bookmarks_to_open(root);
        let tabs = self.bookmark_tab_plan(&ids);
        let destination = OpenTabs {
            panel: id,
            placement: Placement::PanelStart,
            activate: false,
            container: None,
        };
        self.open_bookmark_tabs(&tabs, destination, window, cx);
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
        let mut panel = source.source_tabs.unwrap_or_default();
        panel.id = source.id;
        panel.name = source.name;
        panel.color = source.color;
        panel.linked_bookmark_folder = Some(root);
        panel.bookmark_view = Some(BookmarkViewSettings {
            recent: source.recent,
            auto_convert: source.auto_convert,
        });
        panel.icon = if source.icon == PanelIcon::Books {
            PanelIcon::Tabs
        } else {
            source.icon
        };
        let destination = panel.id;
        let mut layout = self.prefs.borrow().panel_layout().clone();
        layout
            .replace_bookmarks_with_tabs(panel)
            .map_err(anyhow::Error::msg)?;
        self.prefs
            .borrow_mut()
            .save_panel_layout(layout)
            .map_err(anyhow::Error::msg)?;
        self.manually_hidden_panels.remove(&destination);
        if open && !self.folder_bookmarks_to_open(root).is_empty() {
            self.restore_bookmark_panel_tabs(destination, root, window, cx)?;
        } else {
            self.select_panel(destination, window, cx);
        }
        cx.refresh_windows();
        Ok(destination)
    }

    pub(in crate::browser) fn create_tabs_from_bookmark_folder(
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
                let destination = OpenTabs {
                    panel,
                    placement: Placement::PanelStart,
                    activate: false,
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

fn apply_saved_bookmark_folds(tree: &mut Bookmarks, folder: BookmarkId, panel: PanelId) {
    let exceptions = tree
        .ordered_selection(&[folder], true)
        .into_iter()
        .filter_map(|node| {
            let open =
                node.kind == Kind::Folder && node.tab.as_ref().is_some_and(|tab| !tab.folded);
            open.then_some(node.id)
        })
        .collect();
    let folds = BookmarkFolds {
        collapsed: true,
        exceptions,
    };
    tree.set_folds(BookmarkViewKey::Panel(panel), folds.clone());
    tree.set_folds(BookmarkViewKey::Subpanel(panel), folds);
}

fn bookmarks_panel_definition(
    name: String,
    icon: PanelIcon,
    color: ContainerColor,
    root: BookmarkId,
    auto_convert: bool,
) -> AuxiliaryPanel {
    AuxiliaryPanel {
        name,
        icon,
        color,
        root: Some(root),
        auto_convert,
        ..AuxiliaryPanel::new(AuxiliaryPanelKind::Bookmarks)
    }
}

#[cfg(test)]
mod tests {
    use super::{apply_saved_bookmark_folds, bookmarks_panel_definition};
    use crate::bookmarks::{
        BookmarkViewKey, Bookmarks, Kind, OTHER, SavedBookmark, TabBookmark, TabBookmarkDetails,
    };
    use crate::containers::ContainerColor;
    use crate::panel_layout::{AuxiliaryPanelKind, PanelIcon};

    fn tab(id: u64, parent: Option<u64>, title: &str, folded: bool) -> TabBookmark {
        TabBookmark {
            id,
            parent,
            title: title.into(),
            url: Some(format!("https://example.test/{title}")),
            details: Some(TabBookmarkDetails {
                folded,
                ..Default::default()
            }),
        }
    }

    #[test]
    fn saved_panel_folders_stay_open_only_where_their_tab_branch_was_open() {
        let mut tree = Bookmarks::default();
        let folder = tree
            .insert(OTHER, Kind::Folder, "Panel".into(), None, 1)
            .unwrap();
        let tabs = [
            tab(1, None, "Open", false),
            tab(2, Some(1), "Child", false),
            tab(3, None, "Folded", true),
            tab(4, Some(3), "Hidden", false),
            tab(5, None, "Leaf", false),
        ];
        tree.insert_saved(folder, &SavedBookmark::from_tabs(&tabs, true), 2)
            .unwrap();
        let rows: Vec<_> = tree
            .children(folder)
            .iter()
            .map(|node| (node.title.clone(), node.kind, node.id))
            .collect();
        let kinds: Vec<_> = rows
            .iter()
            .map(|(title, kind, _)| (title.as_str(), *kind))
            .collect();
        assert_eq!(
            kinds,
            [
                ("Open", Kind::Folder),
                ("Folded", Kind::Folder),
                ("Leaf", Kind::Bookmark)
            ]
        );

        const PANEL: usize = 7;
        apply_saved_bookmark_folds(&mut tree, folder, PANEL);
        for key in [
            BookmarkViewKey::Panel(PANEL),
            BookmarkViewKey::Subpanel(PANEL),
        ] {
            let folds = tree.folds(key).unwrap();
            let folded: Vec<_> = rows.iter().map(|&(_, _, id)| folds.is_folded(id)).collect();
            assert_eq!(folded, [false, true, true], "{key:?}");
            assert!(folds.is_folded(folder), "{key:?}");
        }
        assert!(tree.folds(BookmarkViewKey::Panel(PANEL + 1)).is_none());
    }

    #[test]
    fn bookmarks_panel_definition_keeps_root_and_auto_convert() {
        let panel = bookmarks_panel_definition(
            "Reading".into(),
            PanelIcon::Bookmarks,
            ContainerColor::Blue,
            OTHER,
            true,
        );
        assert_eq!(panel.kind, AuxiliaryPanelKind::Bookmarks);
        assert_eq!(panel.name, "Reading");
        assert_eq!(panel.color, ContainerColor::Blue);
        assert_eq!(panel.root, Some(OTHER));
        assert!(panel.auto_convert);
    }
}
