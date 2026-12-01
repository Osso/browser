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

use super::bookmark_menu::BookmarkPopup;
use super::sidebar_search::{
    Destination, ResultKey, matches_text, result_style, retain_matches_and_ancestors,
};
use super::style::{self, scaled_px};
use super::{BookmarkCurrent, Browser};
use crate::bookmarks::{BookmarkId, Bookmarks, Drop, Kind, Node, OTHER, ROOTS};
use crate::engine::{Command, TabId};
use crate::tabs::PanelId;

mod selection;
use selection::BookmarkSelection;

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
}

impl BookmarkStore {
    pub(crate) fn load() -> Self {
        let loaded = Bookmarks::default_path().and_then(|path| Ok((Bookmarks::load(&path)?, path)));
        match loaded {
            Ok((tree, path)) => Self {
                tree: Rc::new(tree),
                path: Ok(path),
            },
            Err(error) => {
                let message = format!("Bookmarks unavailable: {error:#}");
                log::error!("{message}");
                Self {
                    tree: Rc::new(Bookmarks::default()),
                    path: Err(message),
                }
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
    folded: HashSet<BookmarkId>,
    scroll: ScrollHandle,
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
            folded: HashSet::new(),
            scroll: ScrollHandle::new(),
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
        self.folded.retain(|id| self.tree.node(*id).is_some());
        self.selection
            .ids
            .retain(|id| self.tree.node(*id).is_some());
    }

    fn rows(&self) -> Vec<(&Node, usize)> {
        self.walk_rows(|id| !self.folded.contains(&id))
    }

    fn walk_rows(&self, expanded: impl Fn(BookmarkId) -> bool) -> Vec<(&Node, usize)> {
        let children = self.tree.child_lists();
        let roots = ROOTS.iter().rev().filter_map(|&(id, _)| self.tree.node(id));
        let mut pending: Vec<_> = roots.map(|root| (root, 0)).collect();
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

    fn filtered_rows(&self, needle: &str) -> Vec<(&Node, usize, bool)> {
        let mut expanded_depth = None;
        let rows = self
            .walk_rows(|_| true)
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

    pub(super) fn search_results(&self, needle: &str) -> Vec<(usize, ResultKey)> {
        self.filtered_rows(needle)
            .into_iter()
            .enumerate()
            .filter_map(|(index, (node, _, matched))| {
                matched.then_some((index, ResultKey::Bookmark(node.id)))
            })
            .collect()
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
    Background,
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
        self.bookmark_tabs(&[self.active], window, cx);
    }

    /// Tab-menu hook: save these tab IDs in Other Bookmarks, in input order.
    /// Tabs without a URL and URLs already in the tree are skipped.
    pub(super) fn bookmark_tabs(
        &mut self,
        tabs: &[TabId],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let pages: Vec<_> = tabs
            .iter()
            .filter_map(|id| self.tabs.get(id))
            .filter(|tab| bookmarkable_url(&tab.url))
            .map(|tab| (tab.title.to_string(), tab.url.clone()))
            .collect();
        if pages
            .iter()
            .all(|(_, url)| self.bookmarks.tree.contains_url(url))
        {
            return;
        }
        let added = chrono::Utc::now().timestamp_micros();
        let result = self.save_bookmark_change(|tree| insert_pages(tree, pages, added), cx);
        if let Err(error) = result {
            self.show_bookmark_error(error, window, cx);
        }
    }

    pub(super) fn save_bookmark_change<T>(
        &mut self,
        change: impl FnOnce(&mut Bookmarks) -> Result<T>,
        cx: &mut Context<Self>,
    ) -> Result<T> {
        let result = self.bookmarks.store.update(cx, |store, cx| {
            let result = store.update_and_save(change)?;
            cx.notify();
            Ok::<_, anyhow::Error>(result)
        })?;
        self.sync_shared_bookmarks(cx);
        Ok(result)
    }

    pub(super) fn bookmark_folder_folded(&self, id: BookmarkId) -> bool {
        self.bookmarks.folded.contains(&id)
    }

    pub(super) fn sync_shared_bookmarks(&mut self, cx: &mut Context<Self>) {
        self.bookmarks.sync_tree(cx);
        self.refresh_bookmark_star(cx);
        self.request_bookmark_icons();
        cx.notify();
    }

    pub(super) fn refresh_bookmark_star(&self, cx: &mut Context<Self>) {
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

    pub(super) fn open_bookmark(
        &mut self,
        id: BookmarkId,
        target: BookmarkOpen,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(url) = self
            .bookmarks
            .tree
            .node(id)
            .and_then(|node| node.url.clone())
        else {
            return;
        };
        match target {
            BookmarkOpen::Foreground(panel) => {
                let placement = self.new_tab_placement_in(panel);
                self.open_tab(panel, placement, Some(url), window, cx)
            }
            BookmarkOpen::Background => {
                let placement = self.new_tab_placement();
                if let Some(tab) = self.create_web_tab(self.active_panel, placement, window, cx) {
                    self.scroll_to_new_tab(tab);
                    self.engine.send(Command::Load { tab, url });
                    cx.notify();
                }
            }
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
                .bookmarks
                .search_results(needle)
                .iter()
                .any(|(_, result)| *result == key)
            {
                self.activate_bookmark_search_result(id, window, cx);
            }
            return;
        }
        match kind {
            Kind::Folder => {
                if !self.bookmarks.folded.remove(&id) {
                    self.bookmarks.folded.insert(id);
                }
                self.request_bookmark_icons();
                cx.notify();
            }
            Kind::Bookmark => {
                self.open_bookmark(id, BookmarkOpen::Foreground(self.active_panel), window, cx)
            }
            Kind::Separator => {}
        }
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
            return self.bookmarks.filtered_rows(needle);
        }
        self.bookmarks
            .rows()
            .into_iter()
            .map(|(node, depth)| (node, depth, false))
            .collect()
    }

    pub(super) fn render_bookmarks_panel(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let filtering = self.sidebar_search.needle().is_some();
        let rows =
            v_flex()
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
                        this.open_bookmark_menu(OTHER, event.position, window, cx);
                    }),
                )
                .children(self.bookmark_rows_for_display().into_iter().map(
                    |(node, depth, matched)| self.render_bookmark_row(node, depth, matched, cx),
                ));
        rows.children(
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
            .child(self.render_bookmark_row_content(node, matched))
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
        row.when(node.kind == Kind::Bookmark, |row| {
            row.cursor_pointer().on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| {
                    this.open_bookmark(id, BookmarkOpen::Background, window, cx);
                }),
            )
        })
    }

    fn render_bookmark_row_content(&self, node: &Node, matched: bool) -> AnyElement {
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
            .min_w_0()
            .gap_1()
            .child(self.render_bookmark_twisty(node, matched))
            .child(self.render_bookmark_icon(node))
            .child(div().truncate().child(title.to_owned()))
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
                    self.bookmarks.folded.contains(&node.id)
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
                let Some(target) = bookmark_drop_target(event, id, folder, root) else {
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
    }

    fn mark_bookmark_drop(&mut self, id: BookmarkId, target: Drop, cx: &mut Context<Self>) {
        let marker = self.bookmarks.tree.can_drop(id, target).then_some(target);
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
        if let Err(error) = self.save_bookmark_change(|tree| tree.move_to(id, target), cx) {
            self.show_bookmark_error(error, window, cx);
        }
    }
}

fn insert_pages(tree: &mut Bookmarks, pages: Vec<(String, String)>, added: i64) -> Result<()> {
    for (title, url) in pages {
        if !tree.contains_url(&url) {
            tree.insert(OTHER, Kind::Bookmark, title, Some(url), added)?;
        }
    }
    Ok(())
}

fn bookmark_drop_target(
    event: &DragMoveEvent<DraggedBookmark>,
    id: BookmarkId,
    folder: bool,
    root: bool,
) -> Option<Drop> {
    let position = event.event.position;
    if !event.bounds.contains(&position) {
        return None;
    }
    let fraction = (position.y - event.bounds.origin.y) / event.bounds.size.height;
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
    use super::insert_pages;
    use crate::bookmarks::{Bookmarks, OTHER};

    #[test]
    fn bulk_bookmark_tabs_preserves_order_and_skips_existing_urls() {
        let atlas = "https://example.org/atlas";
        let birch = "https://example.org/birch";
        let pages = [("Atlas", atlas), ("Duplicate", atlas), ("Birch", birch)];
        let pages = pages.map(|(title, url)| (title.to_owned(), url.to_owned()));
        let mut tree = Bookmarks::default();
        insert_pages(&mut tree, pages.to_vec(), 42).unwrap();
        insert_pages(&mut tree, pages.to_vec(), 43).unwrap();
        let children = tree.children(OTHER);
        let saved: Vec<_> = children
            .iter()
            .map(|node| (node.title.as_str(), node.added))
            .collect();
        assert_eq!(saved, [("Atlas", 42), ("Birch", 42)]);
    }
}
