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
use super::sidebar_search::{
    Destination, ResultKey, matches_text, result_style, retain_matches_and_ancestors,
};
use super::style::{self, SiteIcon, scaled_px, site_icon};
use super::{BookmarkCurrent, Browser};
use crate::bookmarks::{
    BookmarkFolds, BookmarkId, BookmarkViewKey, Bookmarks, Drop, Kind, Node, OTHER, SavedBookmark,
};
use crate::engine::{Command, TabId};
use crate::tabs::PanelId;

mod drag;
mod opening;
mod panel_actions;
pub(super) use panel_actions::SaveBookmarkPanel;
mod restore;
mod scope;
mod selection;
mod view;
#[cfg(test)]
mod view_fuzz;
use opening::Click;
use scope::BookmarkSubpanel;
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
        prune_bookmark_icon_cache(&self.tree, &mut self.icons, &mut self.queried);
        self.selection.retain_existing(&self.tree);
    }

    fn filtered_rows(&self, root: Option<BookmarkId>, needle: &str) -> Vec<(&Node, usize, bool)> {
        filtered_bookmark_rows(&self.tree, root, needle, &self.search_expanded)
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

fn prune_bookmark_icon_cache<T>(
    tree: &Bookmarks,
    icons: &mut HashMap<String, T>,
    queried: &mut HashSet<String>,
) {
    if icons.len() + queried.len() <= 1 {
        icons.retain(|url, _| tree.contains_url(url));
        queried.retain(|url| tree.contains_url(url));
        return;
    }
    let urls: HashSet<_> = tree
        .urls()
        .filter(|&url| icons.contains_key(url) || queried.contains(url))
        .collect();
    icons.retain(|url, _| urls.contains(url.as_str()));
    queried.retain(|url| urls.contains(url.as_str()));
}

fn visible_tree_rows(
    tree: &Bookmarks,
    root: Option<BookmarkId>,
    view: BookmarkViewKey,
) -> Vec<(&Node, usize, bool)> {
    let default_folds = BookmarkFolds::default_for_root(root);
    let folds = tree.folds(view).unwrap_or(&default_folds);
    let mut rows = Vec::new();
    tree.visit_rows(root, |node, depth, has_children| {
        rows.push((node, depth, false));
        has_children && !folds.is_folded(node.id)
    });
    rows
}

fn filtered_bookmark_rows<'a>(
    tree: &'a Bookmarks,
    root: Option<BookmarkId>,
    needle: &str,
    expanded: &HashSet<BookmarkId>,
) -> Vec<(&'a Node, usize, bool)> {
    let mut expanded_depth = None;
    let mut rows = Vec::new();
    tree.visit_rows(root, |node, depth, has_children| {
        if expanded_depth.is_some_and(|parent_depth| depth <= parent_depth) {
            expanded_depth = None;
        }
        let matched = node.kind != Kind::Separator
            && (expanded_depth.is_some() || bookmark_matches(node, needle));
        if expanded_depth.is_none() && expanded.contains(&node.id) {
            expanded_depth = Some(depth);
        }
        rows.push((node, depth, matched));
        has_children
    });
    retain_matches_and_ancestors(rows, |(_, depth, _)| *depth, |(_, _, matched)| *matched)
}

pub(super) fn count_bookmark_search_results(
    tree: &Bookmarks,
    root: Option<BookmarkId>,
    needle: &str,
    recent: bool,
) -> usize {
    if recent {
        return tree.count_matching_links(root, |node| bookmark_matches(node, needle));
    }
    // A matching folder is one result. Expanding it reveals content, not more results.
    let mut count = 0;
    tree.visit_rows(root, |node, _, _| {
        let matched = bookmark_matches(node, needle);
        count += usize::from(matched);
        !matched
    });
    count
}

fn bookmark_matches(node: &Node, needle: &str) -> bool {
    node.parent.is_some() && matches_text(needle, &node.title, node.url.as_deref().unwrap_or(""))
}

#[derive(Clone)]
pub(super) enum BookmarkOpen {
    Foreground(PanelId),
    Background(PanelId),
    Window,
    PrivateWindow,
    #[cfg(feature = "containers")]
    Container(Option<crate::containers::ContainerId>),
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

    pub(in crate::browser) fn activate_bookmark_row(
        &mut self,
        id: BookmarkId,
        kind: Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(needle) = self.sidebar_search.needle() {
            let key = ResultKey::Bookmark(id);
            let visible = self
                .bookmark_search_results(needle)
                .iter()
                .any(|(_, result)| *result == key);
            if visible {
                self.click_bookmark_search_row(id, kind, window, cx);
            }
            return;
        }
        match kind {
            Kind::Folder => self.toggle_bookmark_folder(id, cx),
            Kind::Bookmark => self.click_bookmark_link(id, Click::Left, window, cx),
            Kind::Separator => {}
        }
    }

    fn click_bookmark_search_row(
        &mut self,
        id: BookmarkId,
        kind: Kind,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match kind {
            Kind::Folder => self.activate_bookmark_search_result(id, window, cx),
            Kind::Bookmark => {
                self.clear_sidebar_search(window, cx);
                self.click_bookmark_link(id, Click::Left, window, cx);
            }
            Kind::Separator => (),
        }
    }

    pub(in crate::browser) fn toggle_bookmark_folder(
        &mut self,
        id: BookmarkId,
        cx: &mut Context<Self>,
    ) {
        let auto_close = self.prefs.borrow().bool("bookmarks.autoCloseBookmarks");
        let opens_nonempty =
            self.bookmark_folder_folded(id) && !self.bookmarks.tree.children(id).is_empty();
        let folds = if auto_close && opens_nonempty {
            let exceptions = self.bookmarks.tree.folder_path(id).into_iter().collect();
            BookmarkFolds {
                collapsed: true,
                exceptions,
            }
        } else {
            let mut folds = self.bookmark_folds();
            folds.toggle(id);
            folds
        };
        self.persist_bookmark_folds(folds, cx);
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
        visible_tree_rows(&self.bookmarks.tree, root, self.bookmarks_view_key())
    }

    fn filtered_bookmark_view(&self, needle: &str) -> Vec<(&Node, usize, bool)> {
        let root = self.bookmarks_view_root();
        if !self.bookmarks_recent_view() {
            return self.bookmarks.filtered_rows(root, needle);
        }
        self.bookmarks
            .tree
            .recent_matching(root, |node| bookmark_matches(node, needle))
            .into_iter()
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
            .when(kind != Kind::Separator, |row| {
                let role = if kind == Kind::Folder {
                    Role::Button
                } else {
                    Role::Link
                };
                row.role(role).aria_label(accessible_title(node).to_owned())
            })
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
            || self.bookmarks.selection.contains(id);
        let row = result_style(row, matched, selected, self.sidebar_appearance.dark);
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
        self.set_bookmark_folders_folded(true, cx);
    }

    pub(super) fn expand_bookmark_folders(&mut self, cx: &mut Context<Self>) {
        self.set_bookmark_folders_folded(false, cx);
    }

    fn set_bookmark_folders_folded(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        self.persist_bookmark_folds(
            BookmarkFolds {
                collapsed,
                exceptions: Default::default(),
            },
            cx,
        );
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
        let title = shown_title(node);
        h_flex()
            .w_full()
            .min_w_0()
            .gap_1()
            .when(flags.open, |row| {
                row.text_color(self.sidebar_appearance.accent_mark())
            })
            .child(self.render_bookmark_twisty(node, matched))
            .child(self.render_bookmark_icon(node))
            .child(div().flex_1().truncate().child(title.to_owned()))
            .children(flags.count.map(|count| {
                div()
                    .flex_none()
                    .text_size(self.sidebar_appearance.tab_font() * 0.84)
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
            return slot.child(site_icon(
                SiteIcon::Image(image.clone()),
                size,
                self.sidebar_appearance.frame_bg(),
            ));
        }
        slot.child(
            svg()
                .data(style::icon::WEB)
                .size(size)
                .text_color(style::frame_fg()),
        )
    }
}

/// The bookmark's title, or its address where the title is empty.
fn shown_title(node: &Node) -> &str {
    node.url
        .as_deref()
        .filter(|_| node.title.is_empty())
        .unwrap_or(&node.title)
}

/// `shown_title`, but also with the address for a title of spaces only.
fn accessible_title(node: &Node) -> &str {
    node.url
        .as_deref()
        .filter(|_| node.title.trim().is_empty())
        .unwrap_or(&node.title)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::rc::Rc;

    use super::{
        BookmarkStore, count_bookmark_search_results, filtered_bookmark_rows,
        prune_bookmark_icon_cache, visible_tree_rows,
    };
    use crate::bookmarks::{BookmarkFolds, BookmarkViewKey, Bookmarks, Kind, MENU, OTHER};
    use std::collections::{HashMap, HashSet};

    #[test]
    fn ordinary_tree_display_keeps_folded_folder_rows_and_skips_their_children() {
        let mut tree = Bookmarks::default();
        let folder = tree
            .insert(OTHER, Kind::Folder, "Research".into(), None, 1)
            .unwrap();
        let child = tree
            .insert(
                folder,
                Kind::Bookmark,
                "Article".into(),
                Some("https://example.test/article".into()),
                1,
            )
            .unwrap();
        let separator = tree
            .insert(OTHER, Kind::Separator, String::new(), None, 1)
            .unwrap();
        let sibling = tree
            .insert(
                OTHER,
                Kind::Bookmark,
                "Notes".into(),
                Some("https://example.test/notes".into()),
                1,
            )
            .unwrap();
        let expanded = BookmarkViewKey::Panel(1);
        tree.set_folds(
            expanded,
            BookmarkFolds {
                collapsed: true,
                exceptions: [folder].into_iter().collect(),
            },
        );
        let project = |view| {
            visible_tree_rows(&tree, Some(OTHER), view)
                .into_iter()
                .map(|(node, depth, matched)| (node.id, depth, matched))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            project(BookmarkViewKey::Panel(2)),
            [
                (folder, 0, false),
                (separator, 0, false),
                (sibling, 0, false)
            ]
        );
        assert_eq!(
            project(expanded),
            [
                (folder, 0, false),
                (child, 1, false),
                (separator, 0, false),
                (sibling, 0, false)
            ]
        );
        let all = visible_tree_rows(&tree, None, BookmarkViewKey::All);
        assert!(
            all.iter()
                .any(|(node, depth, matched)| node.id == child && *depth == 2 && !matched)
        );
    }

    #[test]
    fn expanded_search_folders_show_descendants_but_not_separators_or_unrelated_branches() {
        let mut tree = Bookmarks::default();
        let add_folder = |tree: &mut Bookmarks, parent, title: &str| {
            tree.insert(parent, Kind::Folder, title.into(), None, 1)
                .unwrap()
        };
        let outer = add_folder(&mut tree, OTHER, "Atlas");
        let nested = add_folder(&mut tree, outer, "Nested");
        let other = add_folder(&mut tree, OTHER, "Other");
        let later = add_folder(&mut tree, OTHER, "Atlas again");
        for (parent, title) in [
            (nested, "Notes"),
            (outer, "Index"),
            (other, "Hidden"),
            (later, "Appendix"),
        ] {
            tree.insert(
                parent,
                Kind::Bookmark,
                title.into(),
                Some("https://example.test/".into()),
                2,
            )
            .unwrap();
        }
        tree.insert(nested, Kind::Separator, String::new(), None, 2)
            .unwrap();
        let project = |expanded: &HashSet<_>| {
            filtered_bookmark_rows(&tree, Some(OTHER), "atlas", expanded)
                .into_iter()
                .map(|(node, depth, matched)| (node.title.as_str(), depth, matched))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            project(&HashSet::new()),
            [("Atlas", 0, true), ("Atlas again", 0, true)]
        );
        assert_eq!(
            project(&HashSet::from([outer, nested, later])),
            [
                ("Atlas", 0, true),
                ("Nested", 1, true),
                ("Notes", 2, true),
                ("Index", 1, true),
                ("Atlas again", 0, true),
                ("Appendix", 1, true)
            ]
        );
        assert_eq!(
            count_bookmark_search_results(&tree, Some(OTHER), "atlas", false),
            2
        );
    }

    #[test]
    fn search_count_treats_a_matched_folder_as_one_tree_result() {
        let mut tree = Bookmarks::default();
        let folder = tree
            .insert(OTHER, Kind::Folder, "Orchid folder".into(), None, 1)
            .unwrap();
        let url_match = Some("https://example.test/orchid".into());
        for (parent, title, url) in [
            (
                folder,
                "Orchid guide",
                Some("https://example.test/guide".into()),
            ),
            (
                folder,
                "Unrelated",
                Some("https://example.test/unrelated".into()),
            ),
            (OTHER, "Reference", url_match.clone()),
            (MENU, "Orchid menu link", url_match),
        ] {
            tree.insert(parent, Kind::Bookmark, title.into(), url, 2)
                .unwrap();
        }
        assert_eq!(
            count_bookmark_search_results(&tree, Some(OTHER), "orchid", false),
            2
        );
        assert_eq!(
            count_bookmark_search_results(&tree, Some(folder), "orchid", false),
            1
        );
        assert_eq!(
            count_bookmark_search_results(&tree, None, "orchid", false),
            3
        );
        assert_eq!(
            count_bookmark_search_results(&tree, Some(OTHER), "orchid", true),
            2
        );
        assert_eq!(
            count_bookmark_search_results(&tree, Some(OTHER), "folder", true),
            0
        );
        assert_eq!(
            count_bookmark_search_results(&tree, None, "orchid", true),
            3
        );
        assert_eq!(
            count_bookmark_search_results(&tree, Some(folder), "orchid", true),
            1
        );
        assert_eq!(
            count_bookmark_search_results(&tree, Some(999), "orchid", true),
            0
        );
        tree.insert(OTHER, Kind::Separator, String::new(), None, 2)
            .unwrap();
        assert_eq!(
            count_bookmark_search_results(&tree, Some(OTHER), "", false),
            3
        );
        assert_eq!(
            count_bookmark_search_results(&tree, Some(OTHER), "", true),
            3
        );
        assert_eq!(
            count_bookmark_search_results(&tree, Some(999), "orchid", false),
            0
        );
    }

    #[test]
    fn pruning_bookmark_icons_preserves_duplicate_urls_and_independent_queries() {
        let mut tree = Bookmarks::default();
        let duplicate = "https://example.test/duplicate";
        let removed = "https://example.test/removed";
        let queried_only = "https://example.test/queried";
        let [first, second, deleted, _] = [
            (OTHER, duplicate),
            (MENU, duplicate),
            (OTHER, removed),
            (OTHER, queried_only),
        ]
        .map(|(parent, url)| {
            tree.insert(parent, Kind::Bookmark, url.into(), Some(url.into()), 1)
                .unwrap()
        });
        let mut icons = HashMap::from([(duplicate.to_owned(), 11), (removed.to_owned(), 22)]);
        let mut queried = HashSet::from([
            duplicate.to_owned(),
            removed.to_owned(),
            queried_only.to_owned(),
        ]);
        tree.delete(first).unwrap();
        tree.delete(deleted).unwrap();
        prune_bookmark_icon_cache(&tree, &mut icons, &mut queried);
        assert_eq!(icons, HashMap::from([(duplicate.to_owned(), 11)]));
        assert_eq!(
            queried,
            HashSet::from([duplicate.to_owned(), queried_only.to_owned()])
        );
        tree.delete(second).unwrap();
        prune_bookmark_icon_cache(&tree, &mut icons, &mut queried);
        assert!(icons.is_empty());
        assert_eq!(queried, HashSet::from([queried_only.to_owned()]));
    }

    #[test]
    fn failed_bookmark_save_keeps_the_live_snapshot_and_allows_retry() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bookmarks.json");
        let backup = dir.path().join("original.json");
        let mut snapshot = Bookmarks::default();
        let url = "https://example.test/saved";
        let id = snapshot
            .insert(
                OTHER,
                Kind::Bookmark,
                "Original".into(),
                Some(url.into()),
                1,
            )
            .unwrap();
        snapshot.save(&path).unwrap();
        let bytes = fs::read(&path).unwrap();
        let mut store = BookmarkStore {
            tree: Rc::new(snapshot),
            path: Ok(path.clone()),
            loaded: true,
        };
        let edit = |tree: &mut Bookmarks| tree.edit(id, "Changed".into(), Some(url.into()));

        // Block the replacement itself, not the creation of the staging file.
        fs::rename(&path, &backup).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(store.update_and_save(edit).is_err());
        assert_eq!(store.tree.node(id).unwrap().title, "Original");
        assert_eq!(fs::read(&backup).unwrap(), bytes);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);

        fs::remove_dir(&path).unwrap();
        fs::rename(&backup, &path).unwrap();
        store.update_and_save(edit).unwrap();
        assert_eq!(store.tree.node(id).unwrap().title, "Changed");
        let reloaded = Bookmarks::load(&path).unwrap();
        assert_eq!(reloaded.node(id), store.tree.node(id));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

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
