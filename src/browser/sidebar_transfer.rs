//! Drops of closed rows and history visits into the tab sidebar.

use gpui_kit::*;

use super::Browser;
#[cfg(any(feature = "panels", feature = "history"))]
use super::SidebarView;
#[cfg(feature = "panels")]
use super::closed_panel::RestoreOptions;
use super::sidebar::{DropMarker, SidebarTransfer, zone_at};
#[cfg(feature = "panels")]
use super::sidebar_search::Destination;
#[cfg(feature = "panels")]
use crate::closed_tabs::RestoreScope;
#[cfg(feature = "history")]
use crate::engine::Command;
use crate::engine::TabId;
use crate::tabs::Drop;
#[cfg(feature = "panels")]
use crate::tabs::PanelId;
#[cfg(feature = "history")]
use crate::tabs::Placement;

impl Browser {
    #[cfg(any(feature = "panels", feature = "history"))]
    pub(super) fn start_sidebar_transfer(
        &mut self,
        x: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.press_x = x;
        self.sidebar_transfer_drag = true;
        if self.sidebar_search_has_query(cx) {
            self.clear_sidebar_search(window, cx);
        }
        self.show_sidebar_view(SidebarView::Tabs, window, cx);
        cx.notify();
    }

    #[cfg(feature = "panels")]
    pub(super) fn register_panel_transfer(
        &self,
        button: Stateful<Div>,
        panel: PanelId,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let accent = self.sidebar_appearance.accent();
        button
            .drag_over::<SidebarTransfer>(move |style, _, _, _| {
                style.border_1().border_color(accent)
            })
            .on_drag_move(cx.listener(
                move |this, event: &DragMoveEvent<SidebarTransfer>, window, cx| {
                    #[cfg(feature = "bookmarks")]
                    let bookmarks = matches!(event.drag(cx), SidebarTransfer::Bookmarks(_));
                    #[cfg(not(feature = "bookmarks"))]
                    let bookmarks = false;
                    let different_panel = this.sidebar_destination() != Destination::Tabs(panel);
                    if bookmarks && different_panel && event.bounds.contains(&event.event.position)
                    {
                        this.start_sidebar_transfer(event.event.position.x, window, cx);
                        this.select_panel(panel, window, cx);
                    }
                },
            ))
            .on_drop(
                cx.listener(move |this, transfer: &SidebarTransfer, window, cx| {
                    let target = Drop {
                        panel,
                        parent: None,
                        before: None,
                    };
                    this.finish_sidebar_transfer(transfer, target, window, cx);
                }),
            )
    }

    pub(super) fn register_end_transfer(
        &self,
        end: Stateful<Div>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        end.on_drag_move(
            cx.listener(|this, event: &DragMoveEvent<SidebarTransfer>, _, cx| {
                if event.bounds.contains(&event.event.position) {
                    let level_offset = this.level_offset(event.event.position.x);
                    this.set_drop_marker(Some(DropMarker::End { level_offset }), cx);
                }
            }),
        )
        .map_drop(cx)
    }

    pub(super) fn register_row_transfer(
        &self,
        row: Stateful<Div>,
        id: TabId,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        row.on_drag_move(
            cx.listener(move |this, event: &DragMoveEvent<SidebarTransfer>, _, cx| {
                let position = event.event.position;
                let in_viewport = this.commands.scroll.viewport_bounds().contains(&position);
                if event.bounds.contains(&position) && in_viewport && !this.panel_picker_open() {
                    let zone = zone_at(event.bounds, position.y);
                    let level_offset = this.level_offset(position.x);
                    this.set_drop_marker(
                        Some(DropMarker::Row {
                            target: id,
                            zone,
                            level_offset,
                        }),
                        cx,
                    );
                }
            }),
        )
        .map_drop(cx)
    }

    fn finish_sidebar_transfer(
        &mut self,
        transfer: &SidebarTransfer,
        target: Drop,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drop_marker = None;
        match transfer {
            #[cfg(feature = "panels")]
            SidebarTransfer::Closed(id) => self.restore_closed_tabs(
                *id,
                RestoreOptions {
                    scope: RestoreScope::Branch,
                    activate: false,
                    target: Some(target),
                },
                window,
                cx,
            ),
            #[cfg(not(any(feature = "panels", feature = "history", feature = "bookmarks")))]
            transfer => match *transfer {},
            #[cfg(feature = "history")]
            SidebarTransfer::History(urls) => {
                for url in urls {
                    self.open_dropped_visit(url, target, window, cx);
                }
            }
            #[cfg(feature = "bookmarks")]
            SidebarTransfer::Bookmarks(ids) => self.drop_bookmarks_on_tabs(ids, target, window, cx),
        }
        self.session_changed(cx);
        cx.notify();
    }

    #[cfg(feature = "history")]
    fn open_dropped_visit(
        &mut self,
        url: &str,
        target: Drop,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(id) = self.create_web_tab(target.panel, Placement::PanelEnd, window, cx) {
            self.tree.move_branch(id, target);
            self.navigate_inactive_tab(id, url.to_owned());
        }
    }

    #[cfg(feature = "history")]
    pub(super) fn navigate_inactive_tab(&self, id: TabId, url: String) {
        self.engine.send(Command::Load { tab: id, url });
    }
}

trait TransferTarget {
    fn map_drop(self, cx: &mut Context<Browser>) -> Self;
}

impl TransferTarget for Stateful<Div> {
    fn map_drop(self, cx: &mut Context<Browser>) -> Self {
        self.on_drop(cx.listener(|this, transfer: &SidebarTransfer, window, cx| {
            let rows = this.tree.rows(this.active_panel);
            if let Some(target) = this.marker_drop(&rows) {
                this.finish_sidebar_transfer(transfer, target, window, cx);
            }
        }))
    }
}
