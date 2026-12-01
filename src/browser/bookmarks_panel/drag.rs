use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::Browser;
use crate::bookmarks::{BookmarkId, Drop, Kind, Node, OTHER};
use crate::browser::sidebar::DraggedTab;
use crate::browser::style::{self, scaled_px};
use crate::browser::tab_drag::HoverTarget;
use crate::engine::TabId;
use crate::tabs::PanelId;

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

impl Browser {
    pub(in crate::browser) fn register_bookmark_panel_drop(
        &self,
        row: Stateful<Div>,
        root: Option<BookmarkId>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        row.on_drop(cx.listener(move |this, drag: &DraggedTab, window, cx| {
            this.ensure_bookmarks_loaded(cx);
            let target = Drop::Inside(root.unwrap_or(OTHER));
            this.save_dragged_tab_branch(drag.0, target, window, cx);
        }))
    }

    pub(in crate::browser) fn bind_bookmark_nav_hover(
        &self,
        row: Stateful<Div>,
        panel: Option<PanelId>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let hover = HoverTarget::BookmarkPanel(panel);
        row.on_drag_move(
            cx.listener(move |this, event: &DragMoveEvent<DraggedTab>, window, cx| {
                this.update_nav_drag_hover(event, hover, window, cx);
            }),
        )
        .on_drag_move(cx.listener(
            move |this, event: &DragMoveEvent<DraggedBookmark>, window, cx| {
                if event.bounds.contains(&event.event.position) {
                    this.update_drag_hover(hover, event.bounds, window, cx);
                }
            },
        ))
    }

    pub(super) fn register_bookmark_drag(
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
        self.save_dragged_tab_branch(tab, target, window, cx);
    }

    fn save_dragged_tab_branch(
        &mut self,
        tab: TabId,
        target: Drop,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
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
