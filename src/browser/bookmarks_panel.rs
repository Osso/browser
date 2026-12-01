//! Sidebery bookmark rows and the browser actions that operate on the tree.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use anyhow::Result;
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::bookmark_menu::{BookmarkPopup, FolderAction};
use super::sidebar::DraggedTab;
use super::sidebar_search::{
    Destination, ResultKey, matches_text, result_style, retain_matches_and_ancestors,
};
use super::style::{self, scaled_px};
use super::{BookmarkCurrent, Browser};
use crate::bookmarks::{BookmarkId, Bookmarks, Drop, Kind, Node, OTHER, ROOTS, SavedBookmark};
use crate::engine::{Command, TabId};
use crate::tabs::PanelId;

mod opening;
mod panel_actions;
pub(super) use panel_actions::SaveBookmarkPanel;
mod scope;
mod selection;
mod view;
use opening::Click;
use scope::{BookmarkFolds, BookmarkSubpanel, BookmarkViewKey};
use selection::BookmarkSelection;
use view::{BookmarkRowFlags, VisualRow};

pub(super) const BOOKMARKS_NAV: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M6 3h12a1 1 0 0 1 1 1v17l-7-5-7 5V4a1 1 0 0 1 1-1Z" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"/></svg>"#;
const STAR_PATH: &str =
    "M12 2.5 15 8.6 21.7 9.5 16.9 14.3 18 21 12 17.8 6 21 7.1 14.3 2.3 9.5 9 8.6Z";

pub(super) fn bookmark_star_svg(filled: bool) -> Vec<u8> {
    let fill = if filled { "currentColor" } else { "none" };
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="{STAR_PATH}" fill="{fill}" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/></svg>"#).into_bytes()
}

pub(crate) struct BookmarkStore {
    tree: Rc<Bookmarks>,
    path: Result<PathBuf, String>,
    loaded: bool,
}

impl BookmarkStore {
    pub(crate) fn load(eager: bool) -> Self {
        let path = Bookmarks::default_path().map_err(|error| format!("{error:#}"));
        let mut store = Self {
            tree: Rc::new(Bookmarks::default()),
            path,
            loaded: false,
        };
        if eager {
            store.load_once();
        }
        store
    }

    fn load_once(&mut self) {
        if std::mem::replace(&mut self.loaded, true) {
            return;
        }
        let result = self
            .path
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|path| Bookmarks::load(path).map_err(|error| format!("{error:#}")));
        match result {
            Ok(tree) => self.tree = Rc::new(tree),
            Err(error) => {
                let message = format!("Bookmarks unavailable: {error}");
                log::error!("{message}");
                self.path = Err(message);
            }
        }
    }

    fn update_and_save<T>(
        &mut self,
        change: impl FnOnce(&mut Bookmarks) -> Result<T>,
    ) -> Result<T> {
        let path = self
            .path
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        let mut tree = (*self.tree).clone();
        let result = change(&mut tree)?;
        tree.save(path)?;
        self.tree = Rc::new(tree);
        Ok(result)
    }
}

pub(super) struct BookmarksPanel {
    pub(super) tree: Rc<Bookmarks>,
    store: Entity<BookmarkStore>,
    folds: HashMap<BookmarkViewKey, BookmarkFolds>,
    month_overrides: HashSet<(BookmarkViewKey, i32)>,
    subpanel: Option<BookmarkSubpanel>,
    search_expanded: HashSet<BookmarkId>,
    icons: HashMap<String, Arc<Image>>,
    queried: HashSet<String>,
    marker: Option<Drop>,
    selection: BookmarkSelection,
    scroll: ScrollHandle,
    pub(super) popup: Option<BookmarkPopup>,
    pub(super) focus: FocusHandle,
}

impl BookmarksPanel {
    pub(super) fn new(store: Entity<BookmarkStore>, cx: &mut Context<Browser>) -> Self {
        Self {
            tree: store.read(cx).tree.clone(),
            store,
            folds: HashMap::new(),
            month_overrides: HashSet::new(),
            subpanel: None,
            search_expanded: HashSet::new(),
            icons: HashMap::new(),
            queried: HashSet::new(),
            marker: None,
            selection: BookmarkSelection::default(),
            scroll: ScrollHandle::new(),
            popup: None,
            focus: cx.focus_handle(),
        }
    }

    pub(super) fn store(&self) -> &Entity<BookmarkStore> {
        &self.store
    }

    fn sync_tree(&mut self, cx: &App) {
        self.tree = self.store.read(cx).tree.clone();
        self.icons.retain(|url, _| self.tree.contains_url(url));
        self.queried.retain(|url| self.tree.contains_url(url));
        for folds in self.folds.values_mut() {
            folds.exceptions.retain(|id| self.tree.node(*id).is_some());
        }
        self.selection
            .ids
            .retain(|id| self.tree.node(*id).is_some());
    }

    fn walk_rows(
        &self,
        root: Option<BookmarkId>,
        expanded: impl Fn(BookmarkId) -> bool,
    ) -> Vec<(&Node, usize)> {
        let children = self.tree.child_lists();
        let roots = match root {
            Some(root) => children.get(&root).cloned().unwrap_or_default(),
            None => ROOTS
                .iter()
                .filter_map(|&(id, _)| self.tree.node(id))
                .collect(),
        };
        let mut pending: Vec<_> = roots.into_iter().rev().map(|root| (root, 0)).collect();
        let mut rows = Vec::new();
        while let Some((node, depth)) = pending.pop() {
            rows.push((node, depth));
            if let Some(list) = children.get(&node.id)
                && expanded(node.id)
            {
                pending.extend(list.iter().rev().map(|&child| (child, depth + 1)));
            }
        }
        rows
    }

    fn filtered_rows(&self, root: Option<BookmarkId>, needle: &str) -> Vec<(&Node, usize, bool)> {
        let mut expanded_depth = None;
        let rows = self
            .walk_rows(root, |_| true)
            .into_iter()
            .map(|(node, depth)| {
                if expanded_depth.is_some_and(|parent_depth| depth <= parent_depth) {
                    expanded_depth = None;
                }
                let matched = node.kind != Kind::Separator
                    && (expanded_depth.is_some() || bookmark_matches(node, needle));
                if expanded_depth.is_none() && self.search_expanded.contains(&node.id) {
                    expanded_depth = Some(depth);
                }
                (node, depth, matched)
            })
            .collect();
        retain_matches_and_ancestors(rows, |(_, depth, _)| *depth, |(_, _, matched)| *matched)
    }

    pub(super) fn reset_search_folders(&mut self) {
        self.search_expanded.clear();
    }

    pub(super) fn toggle_search_folder(&mut self, id: BookmarkId) {
        if !self.search_expanded.remove(&id) {
            self.search_expanded.insert(id);
        }
    }

    pub(super) fn clear_marker(&mut self) {
        self.marker = None;
    }
}

fn bookmark_matches(node: &Node, needle: &str) -> bool {
    node.parent.is_some() && matches_text(needle, &node.title, node.url.as_deref().unwrap_or(""))
}

#[derive(Clone, Copy)]
struct DraggedBookmark(BookmarkId);

struct BookmarkDragPreview(SharedString);

impl Render for BookmarkDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px_2()
            .py_1()
            .max_w(scaled_px(220.))
            .truncate()
            .rounded(scaled_px(style::RADIUS))
            .bg(style::toolbar_bg())
            .text_color(style::active_fg())
            .child(self.0.clone())
    }
}

#[derive(Clone, Copy)]
pub(super) enum BookmarkOpen {
    Foreground(PanelId),
    Window,
    Container(Option<usize>),
}

pub(super) fn bookmarkable_url(url: &str) -> bool {
    url != "about:blank" && url::Url::parse(url).is_ok()
}

impl Browser {
    pub(super) fn bookmark_current_action(
        &mut self,
        _: &BookmarkCurrent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.bookmark_from_toolbar(window, cx);
    }

    /// Save the selected tabs in input order, including their edges when requested.
    pub(super) fn bookmark_tabs(
        &mut self,
        tabs: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_bookmarks_loaded(cx);
        let entries = self.bookmark_entries(tabs);
        if entries.is_empty() {
            return;
        }
        let ask = self.prefs.borrow().bool("tabs.askNewBookmarkPlace");
        if ask {
            self.show_bookmark_folder_picker(FolderAction::SaveTabs(entries), OTHER, window, cx);
        } else {
            self.save_tabs_in_bookmark_folder(OTHER, &entries, window, cx);
        }
    }

    pub(super) fn bookmark_entries(&self, ids: &[TabId]) -> Vec<SavedBookmark> {
        let tabs: Vec<_> = ids
            .iter()
            .filter_map(|&id| self.bookmarkable_tab(id))
            .collect();
        let preserve = self.prefs.borrow().bool("tabs.tabsTreeBookmarks");
        SavedBookmark::from_tabs(&tabs, preserve)
    }

    pub(super) fn save_bookmark_change<T>(
        &mut self,
        change: impl FnOnce(&mut Bookmarks) -> Result<T>,
        cx: &mut Context<Self>,
    ) -> Result<T> {
        let result = self.bookmarks.store.update(cx, |store, cx| {
            store.load_once();
            let result = store.update_and_save(change)?;
            cx.notify();
            Ok::<_, anyhow::Error>(result)
        })?;
        self.sync_shared_bookmarks(cx);
        Ok(result)
    }

    pub(super) fn bookmark_folder_folded(&self, id: BookmarkId) -> bool {
        let key = self.bookmarks_view_key();
        self.bookmarks.folds.get(&key).map_or_else(
            || self.default_bookmark_folds(),
            |state| state.is_folded(id),
        )
    }

    fn default_bookmark_folds(&self) -> bool {
        self.bookmarks_view_root().is_some()
    }

    fn bookmark_folds_mut(&mut self) -> &mut BookmarkFolds {
        let key = self.bookmarks_view_key();
        let collapsed = self.default_bookmark_folds();
        self.bookmarks
            .folds
            .entry(key)
            .or_insert_with(|| BookmarkFolds {
                collapsed,
                exceptions: HashSet::new(),
            })
    }

    pub(super) fn sync_shared_bookmarks(&mut self, cx: &mut Context<Self>) {
        self.bookmarks.sync_tree(cx);
        self.refresh_bookmark_star(cx);
        self.request_bookmark_icons();
        cx.notify();
    }

    pub(super) fn ensure_bookmarks_loaded(&mut self, cx: &mut Context<Self>) {
        if self.bookmarks.store.read(cx).loaded {
            return;
        }
        self.bookmarks.store.update(cx, |store, cx| {
            store.load_once();
            cx.notify();
        });
        self.bookmarks.sync_tree(cx);
    }

    pub(super) fn refresh_bookmark_star(&mut self, cx: &mut Context<Self>) {
        if bookmarkable_url(self.active_url()) {
            self.ensure_bookmarks_loaded(cx);
        }
        let bookmarked = self
            .tabs
            .get(&self.active)
            .is_some_and(|state| self.bookmarks.tree.contains_url(&state.url));
        self.toolbar
            .update(cx, |toolbar, cx| toolbar.set_bookmarked(bookmarked, cx));
    }

    pub(super) fn request_bookmark_icons(&mut self) {
        if self.sidebar_destination() != Destination::Bookmarks {
            return;
        }
        self.remember_open_tab_icons();
        let urls: Vec<_> = self
            .bookmark_rows_for_display()
            .iter()
            .filter_map(|(node, _, _)| node.url.clone())
            .collect();
        let fresh: Vec<_> = urls
            .into_iter()
            .filter(|url| {
                !self.bookmarks.icons.contains_key(url)
                    && self.bookmarks.queried.insert(url.clone())
            })
            .collect();
        if !fresh.is_empty() {
            self.engine.send(Command::BookmarkIcons(fresh));
        }
    }

    fn remember_open_tab_icons(&mut self) {
        for tab in self.tabs.values() {
            if let Some(icon) = &tab.favicon
                && self.bookmarks.tree.contains_url(&tab.url)
            {
                self.bookmarks.icons.insert(tab.url.clone(), icon.clone());
            }
        }
    }

    pub(super) fn remember_tab_bookmark_icon(&mut self, tab: TabId) {
        let Some(state) = self.tabs.get(&tab) else {
            return;
        };
        let Some(icon) = &state.favicon else { return };
        if self.bookmarks.tree.contains_url(&state.url) {
            self.bookmarks.icons.insert(state.url.clone(), icon.clone());
        }
    }

    pub(super) fn receive_bookmark_icon(&mut self, url: String, png: Arc<Vec<u8>>) {
        if self.bookmarks.tree.contains_url(&url) {
            let image = Arc::new(Image::from_bytes(ImageFormat::Png, png.to_vec()));
            self.bookmarks.icons.entry(url).or_insert(image);
        }
    }

    fn activate_bookmark_row(
        &mut self,
        id: BookmarkId,
        kind: Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(needle) = self.sidebar_search.needle() {
            let key = ResultKey::Bookmark(id);
            if self
                .bookmark_search_results(needle)
                .iter()
                .any(|(_, result)| *result == key)
            {
                self.activate_bookmark_search_result(id, window, cx);
            }
            return;
        }
        match kind {
            Kind::Folder => self.toggle_bookmark_folder(id, cx),
            Kind::Bookmark => self.click_bookmark_link(id, Click::Left, window, cx),
            Kind::Separator => {}
        }
    }

    fn toggle_bookmark_folder(&mut self, id: BookmarkId, cx: &mut Context<Self>) {
        let auto_close = self.prefs.borrow().bool("bookmarks.autoCloseBookmarks");
        let opens_nonempty =
            self.bookmark_folder_folded(id) && !self.bookmarks.tree.children(id).is_empty();
        if auto_close && opens_nonempty {
            let exceptions = self.bookmarks.tree.folder_path(id).into_iter().collect();
            *self.bookmark_folds_mut() = BookmarkFolds {
                collapsed: true,
                exceptions,
            };
        } else {
            self.bookmark_folds_mut().toggle(id);
        }
        self.request_bookmark_icons();
        cx.notify();
    }

    fn click_bookmark_row(
        &mut self,
        id: BookmarkId,
        kind: Kind,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if modifiers.shift || modifiers.control {
            self.select_bookmark_rows(id, modifiers.shift, cx);
        } else if self.bookmarks.selection.ids.is_empty() {
            self.activate_bookmark_row(id, kind, window, cx);
        } else {
            self.replace_bookmark_selection(&[], None, cx);
        }
    }

    fn bookmark_rows_for_display(&self) -> Vec<(&Node, usize, bool)> {
        if let Some(needle) = self.sidebar_search.needle() {
            return self.filtered_bookmark_view(needle);
        }
        let root = self.bookmarks_view_root();
        if self.bookmarks_recent_view() {
            return self
                .bookmarks
                .tree
                .recent(root)
                .into_iter()
                .map(|node| (node, 0, false))
                .collect();
        }
        self.bookmarks
            .walk_rows(root, |id| !self.bookmark_folder_folded(id))
            .into_iter()
            .map(|(node, depth)| (node, depth, false))
            .collect()
    }

    fn filtered_bookmark_view(&self, needle: &str) -> Vec<(&Node, usize, bool)> {
        let root = self.bookmarks_view_root();
        if !self.bookmarks_recent_view() {
            return self.bookmarks.filtered_rows(root, needle);
        }
        self.bookmarks
            .tree
            .recent(root)
            .into_iter()
            .filter(|node| bookmark_matches(node, needle))
            .map(|node| (node, 0, true))
            .collect()
    }

    pub(super) fn bookmark_search_results(&self, needle: &str) -> Vec<(usize, ResultKey)> {
        self.filtered_bookmark_view(needle)
            .into_iter()
            .enumerate()
            .filter_map(|(index, (node, _, matched))| {
                matched.then_some((index, ResultKey::Bookmark(node.id)))
            })
            .collect()
    }

    pub(super) fn render_bookmarks_panel(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let visible = self.bookmark_rows_for_display();
        let meta = self.bookmark_row_meta();
        let filtering = self.sidebar_search.needle().is_some();
        let rows = v_flex()
            .id(("bookmarks-list", usize::from(filtering)))
            .track_scroll(if filtering {
                &self.sidebar_search.scroll
            } else {
                &self.bookmarks.scroll
            })
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(scaled_px(style::MARGIN))
            .gap(scaled_px(style::MARGIN))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    this.open_bookmarks_panel_menu(event.position, window, cx);
                }),
            )
            .children(
                self.bookmark_visual_rows(&visible)
                    .into_iter()
                    .map(|row| match row {
                        VisualRow::Entry(node, depth, matched) => {
                            self.render_bookmark_row(node, depth, matched, meta.flags(node), cx)
                        }
                        VisualRow::Month {
                            id,
                            title,
                            count,
                            open,
                        } => self.render_bookmark_month(id, title, count, open, cx),
                    }),
            );
        v_flex()
            .id("bookmark-viewport")
            .relative()
            .flex_1()
            .min_h_0()
            .children(self.render_bookmark_subpanel_header(cx))
            .child(rows)
            .children(self.render_sticky_bookmark(&visible, cx))
            .children(
                self.bookmarks
                    .store
                    .read(cx)
                    .path
                    .as_ref()
                    .err()
                    .map(|message| div().p_2().child(message.clone())),
            )
    }

    pub(super) fn scroll_bookmarks_to_edge(&self, cx: &mut Context<Self>) {
        let handle = &self.bookmarks.scroll;
        if handle.offset().y < px(0.) {
            handle.set_offset(point(px(0.), px(0.)));
        } else {
            handle.set_offset(point(px(0.), -handle.max_offset().y));
        }
        cx.notify();
    }

    fn render_bookmark_row(
        &self,
        node: &Node,
        depth: usize,
        matched: bool,
        flags: BookmarkRowFlags,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = node.id;
        let kind = node.kind;
        let row = h_flex()
            .id(("bookmark-row", id as usize))
            .relative()
            .flex_none()
            .h(scaled_px(style::TAB_HEIGHT))
            .rounded(scaled_px(style::RADIUS))
            .gap_1()
            .pl(scaled_px(depth as f32 * style::INDENT + style::TAB_PADDING))
            .pr_1()
            .hover(|row| row.bg(style::hover_overlay()))
            .child(self.render_bookmark_row_content(node, matched, flags))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_bookmark_menu(id, event.position, window, cx);
                }),
            )
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.click_bookmark_row(id, kind, event.modifiers(), window, cx);
            }));
        let selected = self.sidebar_search.selected(&ResultKey::Bookmark(id))
            || self.bookmarks.selection.ids.contains(&id);
        let row = result_style(row, matched, selected);
        self.register_bookmark_row_actions(row, node, cx)
    }

    fn register_bookmark_row_actions(
        &self,
        row: Stateful<Div>,
        node: &Node,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = node.id;
        let row = row.when(!self.sidebar_is_previewing_or_filtering(), |row| {
            self.register_bookmark_drag(row, node, cx)
        });
        row.when(node.kind != Kind::Separator, |row| {
            row.cursor_pointer().on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| {
                    this.middle_click_bookmark(id, window, cx);
                }),
            )
        })
    }

    pub(super) fn collapse_bookmark_folders(&mut self, cx: &mut Context<Self>) {
        *self.bookmark_folds_mut() = BookmarkFolds {
            collapsed: true,
            exceptions: HashSet::new(),
        };
        self.request_bookmark_icons();
        cx.notify();
    }

    fn render_bookmark_row_content(
        &self,
        node: &Node,
        matched: bool,
        flags: BookmarkRowFlags,
    ) -> AnyElement {
        if node.kind == Kind::Separator {
            return div()
                .w_full()
                .h(scaled_px(1.))
                .bg(style::indent_line())
                .into_any_element();
        }
        let title = node
            .url
            .as_deref()
            .filter(|_| node.title.is_empty())
            .unwrap_or(&node.title);
        h_flex()
            .w_full()
            .min_w_0()
            .gap_1()
            .when(flags.open, |row| row.text_color(style::accent()))
            .child(self.render_bookmark_twisty(node, matched))
            .child(self.render_bookmark_icon(node))
            .child(div().flex_1().truncate().child(title.to_owned()))
            .children(flags.count.map(|count| {
                div()
                    .flex_none()
                    .text_size(style::tab_font() * 0.84)
                    .child(count.to_string())
            }))
            .into_any_element()
    }

    fn render_bookmark_twisty(&self, node: &Node, matched: bool) -> Div {
        div()
            .size(scaled_px(style::INDENT))
            .flex_none()
            .when(node.kind == Kind::Folder, |slot| {
                let folded = if self.sidebar_search.needle().is_some() {
                    matched && !self.bookmarks.search_expanded.contains(&node.id)
                } else {
                    self.bookmark_folder_folded(node.id)
                };
                let icon = if folded {
                    IconName::ChevronRight
                } else {
                    IconName::ChevronDown
                };
                slot.child(
                    svg()
                        .path(icon.path())
                        .size(scaled_px(style::INDENT))
                        .text_color(style::frame_fg()),
                )
            })
    }

    fn render_bookmark_icon(&self, node: &Node) -> Div {
        let size = scaled_px(style::FAVICON);
        let slot = div().size(size).flex_none();
        if node.kind == Kind::Folder {
            return slot.child(
                svg()
                    .path(IconName::Folder.path())
                    .size(size)
                    .text_color(style::frame_fg()),
            );
        }
        if let Some(image) = node
            .url
            .as_ref()
            .and_then(|url| self.bookmarks.icons.get(url))
        {
            return slot.child(img(image.clone()).size(size));
        }
        slot.child(
            svg()
                .data(style::icon::WEB)
                .size(size)
                .text_color(style::frame_fg()),
        )
    }

    fn register_bookmark_drag(
        &self,
        row: Stateful<Div>,
        node: &Node,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = node.id;
        let folder = node.kind == Kind::Folder;
        let root = node.parent.is_none();
        let title: SharedString = node.title.clone().into();
        row.when(!root, |row| {
            row.on_drag(DraggedBookmark(id), move |_, _, _, cx| {
                cx.new(|_| BookmarkDragPreview(title.clone()))
            })
        })
        .map(|row| paint_drop_marker(row, id, self.bookmarks.marker))
        .on_drag_move(
            cx.listener(move |this, event: &DragMoveEvent<DraggedBookmark>, _, cx| {
                let Some(target) =
                    bookmark_drop_target(event.event.position, event.bounds, id, folder, root)
                else {
                    return;
                };
                this.mark_bookmark_drop(event.drag(cx).0, target, cx);
            }),
        )
        .on_drop(
            cx.listener(move |this, drag: &DraggedBookmark, window, cx| {
                this.drop_bookmark(drag.0, id, window, cx);
            }),
        )
        .on_drag_move(
            cx.listener(move |this, event: &DragMoveEvent<DraggedTab>, _, cx| {
                if let Some(target) =
                    bookmark_drop_target(event.event.position, event.bounds, id, folder, root)
                {
                    this.set_bookmark_marker(Some(target), cx);
                }
            }),
        )
        .on_drop(cx.listener(move |this, drag: &DraggedTab, window, cx| {
            this.drop_tab_on_bookmarks(drag.0, id, window, cx);
        }))
    }

    fn mark_bookmark_drop(&mut self, id: BookmarkId, target: Drop, cx: &mut Context<Self>) {
        let selected = self.bookmark_menu_selection(id);
        let marker = selected
            .iter()
            .all(|&id| self.bookmarks.tree.can_drop(id, target))
            .then_some(target);
        self.set_bookmark_marker(marker, cx);
    }

    fn set_bookmark_marker(&mut self, marker: Option<Drop>, cx: &mut Context<Self>) {
        if self.bookmarks.marker != marker {
            self.bookmarks.marker = marker;
            cx.notify();
        }
    }

    fn drop_bookmark(
        &mut self,
        id: BookmarkId,
        anchor: BookmarkId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self.bookmarks.marker.take() else {
            return;
        };
        if drop_anchor(target) != anchor {
            return;
        }
        let ids = self.bookmark_menu_selection(id);
        if let Err(error) = self.save_bookmark_change(|tree| tree.move_selected(&ids, target), cx) {
            self.show_bookmark_error(error, window, cx);
        }
    }

    fn drop_tab_on_bookmarks(
        &mut self,
        tab: TabId,
        anchor: BookmarkId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(target) = self
            .bookmarks
            .marker
            .take()
            .filter(|target| drop_anchor(*target) == anchor)
        else {
            return;
        };
        let entries = self.bookmark_entries(&self.tree.branch(tab));
        if entries.is_empty() {
            return;
        }
        let added = chrono::Utc::now().timestamp_micros();
        if let Err(error) =
            self.save_bookmark_change(|tree| tree.insert_saved_at(target, &entries, added), cx)
        {
            self.show_bookmark_error(error, window, cx);
        }
    }
}

fn bookmark_drop_target(
    position: Point<Pixels>,
    bounds: Bounds<Pixels>,
    id: BookmarkId,
    folder: bool,
    root: bool,
) -> Option<Drop> {
    if !bounds.contains(&position) {
        return None;
    }
    let fraction = (position.y - bounds.origin.y) / bounds.size.height;
    let target = if root || (folder && (0.25..0.75).contains(&fraction)) {
        Drop::Inside(id)
    } else if fraction < 0.5 {
        Drop::Before(id)
    } else {
        Drop::After(id)
    };
    Some(target)
}

fn drop_anchor(target: Drop) -> BookmarkId {
    match target {
        Drop::Before(id) | Drop::Inside(id) | Drop::After(id) => id,
    }
}

fn paint_drop_marker(row: Stateful<Div>, id: BookmarkId, marker: Option<Drop>) -> Stateful<Div> {
    let Some(marker) = marker.filter(|&target| drop_anchor(target) == id) else {
        return row;
    };
    let line = div()
        .absolute()
        .left_0()
        .right_0()
        .h(scaled_px(1.))
        .bg(style::accent());
    match marker {
        Drop::Before(_) => row.child(line.top_0()),
        Drop::After(_) => row.child(line.bottom_0()),
        Drop::Inside(_) => row
            .bg(style::active_bg())
            .border_1()
            .border_color(style::accent()),
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::BookmarkStore;
    use crate::bookmarks::{Bookmarks, Kind, OTHER};

    #[test]
    fn deferred_load_reads_bookmarks_only_after_first_use() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bookmarks.json");
        let mut store = BookmarkStore {
            tree: Rc::new(Bookmarks::default()),
            path: Ok(path.clone()),
            loaded: false,
        };
        let mut snapshot = Bookmarks::default();
        let url = "https://example.test/loaded";
        snapshot
            .insert(
                OTHER,
                Kind::Bookmark,
                "Loaded later".into(),
                Some(url.into()),
                1,
            )
            .unwrap();
        snapshot.save(&path).unwrap();
        assert!(!store.tree.contains_url(url));
        store.load_once();
        assert!(store.tree.contains_url(url));
    }
}
