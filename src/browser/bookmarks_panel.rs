//! Sidebery bookmark rows and the browser actions that operate on the tree.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context as _, Result};
use gpui_kit::assets::IconName;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::bookmark_menu::BookmarkPopup;
use super::style::{self, scaled_px};
use super::{BookmarkCurrent, Browser, SidebarView};
use crate::bookmarks::{BookmarkId, Bookmarks, Drop, Kind, Node, OTHER, ROOTS};
use crate::engine::{Command, TabId};
use crate::tabs::PanelId;

pub(super) const BOOKMARKS_NAV: &[u8] = br#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="M6 3h12a1 1 0 0 1 1 1v17l-7-5-7 5V4a1 1 0 0 1 1-1Z" fill="none" stroke="currentColor" stroke-width="2" stroke-linejoin="round"/></svg>"#;
const STAR_PATH: &str =
    "M12 2.5 15 8.6 21.7 9.5 16.9 14.3 18 21 12 17.8 6 21 7.1 14.3 2.3 9.5 9 8.6Z";

pub(super) fn bookmark_star_svg(filled: bool) -> Vec<u8> {
    let fill = if filled { "currentColor" } else { "none" };
    format!(r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><path d="{STAR_PATH}" fill="{fill}" stroke="currentColor" stroke-width="1.5" stroke-linejoin="round"/></svg>"#).into_bytes()
}

pub(super) struct BookmarksPanel {
    pub(super) tree: Bookmarks,
    path: Option<PathBuf>,
    error: Option<String>,
    folded: HashSet<BookmarkId>,
    icons: HashMap<String, Arc<Image>>,
    queried: HashSet<String>,
    marker: Option<Drop>,
    pub(super) popup: Option<BookmarkPopup>,
    pub(super) focus: FocusHandle,
}

impl BookmarksPanel {
    pub(super) fn load(cx: &mut Context<Browser>) -> Self {
        let loaded = Bookmarks::default_path().and_then(|path| Ok((Bookmarks::load(&path)?, path)));
        let (tree, path, error) = match loaded {
            Ok((tree, path)) => (tree, Some(path), None),
            Err(error) => {
                let message = format!("Bookmarks unavailable: {error:#}");
                log::error!("{message}");
                (Bookmarks::default(), None, Some(message))
            }
        };
        Self {
            tree,
            path,
            error,
            folded: HashSet::new(),
            icons: HashMap::new(),
            queried: HashSet::new(),
            marker: None,
            popup: None,
            focus: cx.focus_handle(),
        }
    }

    fn update_and_save(&mut self, change: impl FnOnce(&mut Bookmarks) -> Result<()>) -> Result<()> {
        let path = self.path.as_deref().with_context(|| {
            self.error
                .as_deref()
                .unwrap_or("Bookmark store unavailable")
                .to_owned()
        })?;
        let mut tree = self.tree.clone();
        change(&mut tree)?;
        tree.save(path)?;
        self.tree = tree;
        self.icons.retain(|url, _| self.tree.contains_url(url));
        self.queried.retain(|url| self.tree.contains_url(url));
        self.folded.retain(|id| self.tree.node(*id).is_some());
        Ok(())
    }

    fn rows(&self) -> Vec<(&Node, usize)> {
        let children = self.tree.child_lists();
        let roots = ROOTS.iter().rev().filter_map(|&(id, _)| self.tree.node(id));
        let mut pending: Vec<_> = roots.map(|root| (root, 0)).collect();
        let mut rows = Vec::new();
        while let Some((node, depth)) = pending.pop() {
            rows.push((node, depth));
            if let Some(list) = children.get(&node.id)
                && !self.folded.contains(&node.id)
            {
                pending.extend(list.iter().rev().map(|&child| (child, depth + 1)));
            }
        }
        rows
    }

    pub(super) fn clear_marker(&mut self) {
        self.marker = None;
    }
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
    pub(super) fn toggle_bookmarks(&mut self, cx: &mut Context<Self>) {
        self.sidebar_view = if self.sidebar_view == SidebarView::Bookmarks {
            SidebarView::Tabs
        } else {
            SidebarView::Bookmarks
        };
        self.request_bookmark_icons();
        cx.notify();
    }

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

    pub(super) fn save_bookmark_change(
        &mut self,
        change: impl FnOnce(&mut Bookmarks) -> Result<()>,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.bookmarks.update_and_save(change)?;
        self.refresh_bookmark_star(cx);
        self.request_bookmark_icons();
        cx.notify();
        Ok(())
    }

    pub(super) fn refresh_bookmark_star(&self, cx: &mut Context<Self>) {
        let bookmarked = self
            .tabs
            .get(&self.active)
            .is_some_and(|state| self.bookmarks.tree.contains_url(&state.url));
        self.toolbar
            .update(cx, |toolbar, cx| toolbar.set_bookmarked(bookmarked, cx));
    }

    fn request_bookmark_icons(&mut self) {
        if self.sidebar_view != SidebarView::Bookmarks {
            return;
        }
        self.remember_open_tab_icons();
        let urls: Vec<_> = self
            .bookmarks
            .rows()
            .iter()
            .filter_map(|(node, _)| node.url.clone())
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
        let placement = self.new_tab_placement();
        match target {
            BookmarkOpen::Foreground(panel) => {
                self.open_tab(panel, placement, Some(url), window, cx)
            }
            BookmarkOpen::Background => {
                if let Some(tab) = self.create_web_tab(self.active_panel, placement, window, cx) {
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

    pub(super) fn render_bookmarks_panel(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        v_flex()
            .id("bookmarks-list")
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
            .children(
                self.bookmarks
                    .error
                    .as_ref()
                    .map(|message| div().p_2().child(message.clone())),
            )
            .children(
                self.bookmarks
                    .rows()
                    .into_iter()
                    .map(|(node, depth)| self.render_bookmark_row(node, depth, cx)),
            )
    }

    fn render_bookmark_row(
        &self,
        node: &Node,
        depth: usize,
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
            .child(self.render_bookmark_row_content(node))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.open_bookmark_menu(id, event.position, window, cx);
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                this.activate_bookmark_row(id, kind, window, cx)
            }));
        let row = self.register_bookmark_drag(row, node, cx);
        row.when(kind == Kind::Bookmark, |row| {
            row.cursor_pointer().on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| {
                    this.open_bookmark(id, BookmarkOpen::Background, window, cx);
                }),
            )
        })
    }

    fn render_bookmark_row_content(&self, node: &Node) -> AnyElement {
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
            .child(self.render_bookmark_twisty(node))
            .child(self.render_bookmark_icon(node))
            .child(div().truncate().child(title.to_owned()))
            .into_any_element()
    }

    fn render_bookmark_twisty(&self, node: &Node) -> Div {
        div()
            .size(scaled_px(style::INDENT))
            .flex_none()
            .when(node.kind == Kind::Folder, |slot| {
                let icon = if self.bookmarks.folded.contains(&node.id) {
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
