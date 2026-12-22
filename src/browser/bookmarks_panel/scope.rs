use chrono::{Datelike, Local, TimeZone as _};
use gpui_kit::component::h_flex;
use gpui_kit::*;

use super::Browser;
use crate::bookmarks::{BookmarkFolds, BookmarkId, BookmarkViewKey, Bookmarks, Kind, Node};
use crate::browser::SidebarView;
use crate::browser::commands::PanelShortcutTarget;
use crate::browser::sidebar_search::Destination;
use crate::browser::style::{self, scaled_px};
use crate::panel_layout::{AuxiliaryPanel, AuxiliaryPanelKind};
use crate::tabs::PanelId;

pub(super) struct BookmarkSubpanel {
    host: PanelId,
    path: Vec<Option<BookmarkId>>,
    depth: usize,
}

// Chrono's supported calendar years cannot produce this month index.
const UNKNOWN_MONTH: i32 = i32::MIN;

pub(super) struct BookmarkMonth {
    pub id: i32,
    pub title: String,
    pub entries: std::ops::Range<usize>,
}

pub(super) fn normalized_bookmark_root(
    tree: &Bookmarks,
    configured: Option<BookmarkId>,
) -> Option<BookmarkId> {
    configured.filter(|&id| tree.node(id).is_some_and(|node| node.kind == Kind::Folder))
}

impl Browser {
    pub(in crate::browser) fn bookmark_folder_folded(&self, id: BookmarkId) -> bool {
        let key = self.bookmarks_view_key();
        self.bookmarks.tree.folds(key).map_or_else(
            || BookmarkFolds::default_for_root(self.bookmarks_view_root()).collapsed,
            |state| state.is_folded(id),
        )
    }

    pub(in crate::browser) fn bookmark_folds(&self) -> BookmarkFolds {
        let key = self.bookmarks_view_key();
        self.bookmarks
            .tree
            .folds(key)
            .cloned()
            .unwrap_or_else(|| BookmarkFolds::default_for_root(self.bookmarks_view_root()))
    }

    pub(super) fn persist_bookmark_folds(&mut self, folds: BookmarkFolds, cx: &mut Context<Self>) {
        let key = self.bookmarks_view_key();
        if let Err(error) = self.save_bookmark_change(
            |tree| {
                tree.set_folds(key, folds);
                Ok(())
            },
            cx,
        ) {
            log::error!("save bookmark folder state: {error:#}");
        }
    }

    pub(in crate::browser) fn current_bookmarks_auxiliary(&self) -> Option<AuxiliaryPanel> {
        if let Some(preview) = self.sidebar_search.preview {
            return match preview {
                PanelShortcutTarget::Auxiliary(id, AuxiliaryPanelKind::Bookmarks) => {
                    self.auxiliary_panel(id)
                }
                _ => None,
            };
        }
        if self.sidebar_view != SidebarView::Bookmarks || self.bookmarks.subpanel.is_some() {
            return None;
        }
        self.active_auxiliary_panel()
            .filter(|panel| panel.kind == AuxiliaryPanelKind::Bookmarks)
    }

    pub(super) fn bookmarks_view_key(&self) -> BookmarkViewKey {
        if let Some(subpanel) = &self.bookmarks.subpanel {
            return BookmarkViewKey::Subpanel(subpanel.host);
        }
        self.current_bookmarks_auxiliary()
            .map_or(BookmarkViewKey::All, |panel| {
                BookmarkViewKey::Panel(panel.id)
            })
    }

    pub(in crate::browser) fn bookmarks_view_root(&self) -> Option<BookmarkId> {
        normalized_bookmark_root(&self.bookmarks.tree, self.configured_bookmarks_root())
    }

    fn configured_bookmarks_root(&self) -> Option<BookmarkId> {
        let preview = self.sidebar_search.preview;
        if preview == Some(PanelShortcutTarget::View(Destination::Bookmarks))
            && self.sidebar_view == SidebarView::Tabs
        {
            return self.panel(self.active_panel).linked_bookmark_folder;
        }
        if preview.is_none()
            && let Some(subpanel) = &self.bookmarks.subpanel
        {
            return subpanel.path[subpanel.depth];
        }
        self.current_bookmarks_auxiliary()
            .and_then(|panel| panel.root)
    }

    pub(super) fn bookmarks_recent_view(&self) -> bool {
        self.current_bookmarks_auxiliary()
            .is_some_and(|panel| panel.recent)
    }

    pub(super) fn bookmark_month_open(&self, month: i32, index: usize) -> bool {
        let default = index < 2;
        default
            != self
                .bookmarks
                .month_overrides
                .contains(&(self.bookmarks_view_key(), month))
    }

    pub(super) fn toggle_bookmark_month(&mut self, month: i32, cx: &mut Context<Self>) {
        let key = (self.bookmarks_view_key(), month);
        if !self.bookmarks.month_overrides.remove(&key) {
            self.bookmarks.month_overrides.insert(key);
        }
        self.replace_bookmark_selection(&[], None, cx);
        self.request_bookmark_icons();
    }

    pub(in crate::browser) fn open_bookmarks_subpanel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.prefs.borrow().bool("sidebar.subpanel_bookmarks") {
            return;
        }
        if self.sidebar_view == SidebarView::Bookmarks
            && let Some(subpanel) = &self.bookmarks.subpanel
        {
            if subpanel.depth + 1 < subpanel.path.len() {
                self.browse_linked_bookmark_path(1, cx);
            } else {
                self.show_sidebar_view(SidebarView::Tabs, window, cx);
            }
            return;
        }
        self.show_linked_bookmarks(window, cx);
    }

    pub(in crate::browser) fn show_linked_bookmarks(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_bookmarks_loaded(cx);
        let host = self.active_panel;
        let linked = self.panel(host).linked_bookmark_folder;
        let linked_path = linked
            .map(|id| self.bookmarks.tree.folder_path(id))
            .unwrap_or_default();
        let mut path: Vec<_> = linked_path.into_iter().map(Some).collect();
        path.push(None);
        self.active_auxiliary = None;
        self.show_sidebar_view(SidebarView::Bookmarks, window, cx);
        self.bookmarks.subpanel = Some(BookmarkSubpanel {
            host,
            path,
            depth: 0,
        });
        self.request_bookmark_icons();
        cx.notify();
    }

    pub(in crate::browser) fn dismiss_bookmark_subpanel(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.bookmarks.subpanel.is_some() {
            self.show_sidebar_view(SidebarView::Tabs, window, cx);
        }
    }

    pub(in crate::browser) fn clear_bookmark_subpanel(&mut self) {
        self.bookmarks.subpanel = None;
    }

    pub(in crate::browser) fn unload_bookmark_view(&mut self) {
        self.bookmarks.month_overrides.clear();
        self.bookmarks.search_expanded.clear();
        self.bookmarks.icons.clear();
        self.bookmarks.queried.clear();
        self.clear_bookmark_selection();
    }

    pub(super) fn render_bookmark_subpanel_header(&self, cx: &mut Context<Self>) -> Option<Div> {
        let subpanel = self.bookmarks.subpanel.as_ref()?;
        let root = subpanel.path[subpanel.depth];
        let name = root
            .and_then(|root| self.bookmarks.tree.node(root))
            .map_or("Bookmarks", |node| &node.title);
        if subpanel.path.len() == 1 {
            return None;
        }
        Some(
            h_flex()
                .h(scaled_px(style::TAB_HEIGHT))
                .flex_none()
                .gap_1()
                .px_1()
                .children(
                    (subpanel.depth + 1 < subpanel.path.len())
                        .then(|| subpanel_button("↑", "Parent folder", 1, cx)),
                )
                .child(div().truncate().flex_1().child(name.to_owned()))
                .children(
                    (subpanel.depth > 0).then(|| subpanel_button("↓", "Child folder", -1, cx)),
                ),
        )
    }

    fn browse_linked_bookmark_path(&mut self, step: isize, cx: &mut Context<Self>) {
        let Some(subpanel) = &mut self.bookmarks.subpanel else {
            return;
        };
        let depth = subpanel.depth.saturating_add_signed(step);
        subpanel.depth = depth.min(subpanel.path.len() - 1);
        self.bookmarks.scroll.set_offset(point(px(0.), px(0.)));
        self.replace_bookmark_selection(&[], None, cx);
        self.request_bookmark_icons();
    }
}

pub(super) fn bookmark_months<'a>(
    bookmarks: impl IntoIterator<Item = &'a Node>,
) -> Vec<BookmarkMonth> {
    let mut months: Vec<BookmarkMonth> = Vec::new();
    for (index, node) in bookmarks.into_iter().enumerate() {
        let date = Local.timestamp_micros(node.added).single();
        let id = date.as_ref().map_or(UNKNOWN_MONTH, |date| {
            date.year() * 12 + date.month0() as i32
        });
        if let Some(last) = months.last_mut().filter(|month| month.id == id) {
            last.entries.end = index + 1;
        } else {
            let title = date.map_or_else(
                || "Unknown date".into(),
                |date| date.format("%B, %Y").to_string(),
            );
            months.push(BookmarkMonth {
                id,
                title,
                entries: index..index + 1,
            });
        }
    }
    months
}

fn subpanel_button(
    arrow: &'static str,
    label: &'static str,
    step: isize,
    cx: &mut Context<Browser>,
) -> Stateful<Div> {
    div()
        .id(arrow)
        .role(Role::Button)
        .aria_label(label)
        .rounded(scaled_px(style::RADIUS))
        .px_2()
        .cursor_pointer()
        .hover(|div| div.bg(style::hover_overlay()))
        .child(arrow)
        .on_click(cx.listener(move |this, _, _, cx| {
            this.browse_linked_bookmark_path(step, cx);
        }))
}

#[cfg(test)]
mod tests {
    use chrono::TimeZone as _;

    use super::super::visible_tree_rows;
    use super::{bookmark_months, normalized_bookmark_root};
    use crate::bookmarks::{BookmarkViewKey, Bookmarks, Kind, MENU, OTHER, TOOLBAR};

    #[test]
    fn invalid_configured_roots_show_the_unrooted_tree_with_expanded_defaults() {
        let mut tree = Bookmarks::default();
        let folder = tree
            .insert(OTHER, Kind::Folder, "Research".into(), None, 1)
            .unwrap();
        let nested = tree
            .insert(folder, Kind::Folder, "Sources".into(), None, 1)
            .unwrap();
        let link = tree
            .insert(
                nested,
                Kind::Bookmark,
                "Article".into(),
                Some("https://example.test/article".into()),
                1,
            )
            .unwrap();
        let separator = tree
            .insert(OTHER, Kind::Separator, String::new(), None, 1)
            .unwrap();
        let view = BookmarkViewKey::Panel(7);
        for configured in [None, Some(999), Some(link), Some(separator)] {
            let root = normalized_bookmark_root(&tree, configured);
            assert_eq!(root, None);
            assert!(
                visible_tree_rows(&tree, root, view)
                    .iter()
                    .any(|(node, depth, _)| node.id == link && *depth == 3)
            );
        }
        let root = normalized_bookmark_root(&tree, Some(folder));
        assert_eq!(root, Some(folder));
        let rows = visible_tree_rows(&tree, root, view);
        assert_eq!(
            rows.iter()
                .map(|(node, depth, _)| (node.id, *depth))
                .collect::<Vec<_>>(),
            [(nested, 0)]
        );
    }

    #[test]
    fn fixed_roots_show_only_their_own_children_at_depth_zero() {
        let mut tree = Bookmarks::default();
        let roots = [TOOLBAR, MENU, OTHER];
        let children = roots.map(|root| {
            tree.insert(
                root,
                Kind::Bookmark,
                format!("Bookmark in root {root}"),
                Some(format!("https://example.test/root/{root}")),
                1,
            )
            .unwrap()
        });

        for (root, child) in roots.into_iter().zip(children) {
            let normalized = normalized_bookmark_root(&tree, Some(root));
            assert_eq!(normalized, Some(root));
            let rows = visible_tree_rows(&tree, normalized, BookmarkViewKey::Panel(7));
            let visible = rows
                .iter()
                .map(|(node, depth, _)| (node.id, *depth))
                .collect::<Vec<_>>();
            assert_eq!(visible, [(child, 0)], "root {root}");
        }
    }

    #[test]
    fn recent_months_keep_out_of_range_dates_visible_in_an_unknown_group() {
        let mut tree = Bookmarks::default();
        let known = chrono::Utc
            .with_ymd_and_hms(2025, 3, 15, 12, 0, 0)
            .unwrap()
            .timestamp_micros();
        for (title, added) in [
            ("Unknown first", i64::MAX),
            ("Unknown second", i64::MAX),
            ("Known", known),
        ] {
            tree.insert(
                OTHER,
                Kind::Bookmark,
                title.into(),
                Some("https://example.test/article".into()),
                added,
            )
            .unwrap();
        }
        let rows = tree.recent(Some(OTHER));
        let months = bookmark_months(rows.iter().copied());
        assert_eq!(months.len(), 2);
        assert_eq!(months[0].title, "Unknown date");
        assert_eq!(
            rows[months[0].entries.clone()]
                .iter()
                .map(|node| node.title.as_str())
                .collect::<Vec<_>>(),
            ["Unknown first", "Unknown second"]
        );
        assert_eq!(months[1].title, "March, 2025");
        assert_eq!(rows[months[1].entries.clone()][0].title, "Known");
    }

    #[test]
    fn january_of_year_zero_is_not_grouped_with_unknown_dates() {
        let mut tree = Bookmarks::default();
        let january = chrono::Utc
            .with_ymd_and_hms(0, 1, 15, 12, 0, 0)
            .unwrap()
            .timestamp_micros();
        for (title, added) in [("Unknown", i64::MAX), ("January", january)] {
            tree.insert(
                OTHER,
                Kind::Bookmark,
                title.into(),
                Some("https://example.test/article".into()),
                added,
            )
            .unwrap();
        }
        let rows = tree.recent(Some(OTHER));
        let months = bookmark_months(rows.iter().copied());
        assert_eq!(months.len(), 2);
        assert_eq!(months[0].title, "Unknown date");
        assert_eq!(rows[months[0].entries.clone()][0].title, "Unknown");
        assert_eq!(months[1].id, 0);
        assert_eq!(rows[months[1].entries.clone()][0].title, "January");
        assert_ne!(months[0].id, months[1].id);
    }

    #[test]
    fn recent_months_group_prepared_entries_without_reordering_ties() {
        let mut tree = Bookmarks::default();
        let folder = tree
            .insert(OTHER, Kind::Folder, "Scope".into(), None, 1)
            .unwrap();
        let other = tree
            .insert(OTHER, Kind::Folder, "Other".into(), None, 1)
            .unwrap();
        for (parent, title, month) in [
            (folder, "January", 1),
            (folder, "First March", 3),
            (folder, "Second March", 3),
            (other, "Excluded", 4),
            (folder, "February", 2),
        ] {
            // Midmonth stays in the same calendar month in every local time zone.
            let added = chrono::Utc
                .with_ymd_and_hms(2025, month, 15, 12, 0, 0)
                .unwrap()
                .timestamp_micros();
            tree.insert(
                parent,
                Kind::Bookmark,
                title.into(),
                Some(format!("https://example.test/{month}")),
                added,
            )
            .unwrap();
        }
        let rows = tree.recent(Some(folder));
        let months = bookmark_months(rows.iter().copied());
        assert_eq!(
            months
                .iter()
                .map(|month| (
                    month.id,
                    month.title.as_str(),
                    rows[month.entries.clone()]
                        .iter()
                        .map(|node| node.title.as_str())
                        .collect::<Vec<_>>()
                ))
                .collect::<Vec<_>>(),
            [
                (
                    2025 * 12 + 2,
                    "March, 2025",
                    vec!["First March", "Second March"]
                ),
                (2025 * 12 + 1, "February, 2025", vec!["February"]),
                (2025 * 12, "January, 2025", vec!["January"])
            ]
        );
    }
}
