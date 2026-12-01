use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{Browser, DraggedTab, TabId, scaled_px, style};

const PREVIEW_ROWS: usize = 5;
const PREVIEW_MAX_DEPTH: usize = 3;

struct TabPreviewRow {
    id: TabId,
    depth: usize,
    title: SharedString,
}

pub(super) struct TabDragPreview {
    rows: Vec<TabPreviewRow>,
    count: usize,
}

pub(super) fn render_drag_preview(
    cx: &Context<Browser>,
) -> impl Fn(&DraggedTab, Point<Pixels>, &mut Window, &mut App) -> Entity<TabDragPreview> + 'static
{
    let browser = cx.weak_entity();
    move |dragged, _, _, cx| {
        let view = browser.upgrade().map(|browser| {
            browser.update(cx, |browser, _| {
                browser.begin_tab_drag(dragged);
                browser.drag_preview(dragged)
            })
        });
        cx.new(|_| {
            view.unwrap_or_else(|| TabDragPreview {
                rows: Vec::new(),
                count: 0,
            })
        })
    }
}

impl Browser {
    fn drag_preview(&self, dragged: &DraggedTab) -> TabDragPreview {
        let mut rows = Vec::new();
        let mut count = 0;
        for &root in dragged.roots() {
            let branch = self.tree.branch(root);
            count += branch.len();
            let remaining = PREVIEW_ROWS.saturating_sub(rows.len());
            let level = self.tree.ancestors(root).count();
            rows.extend(
                branch
                    .into_iter()
                    .take(remaining)
                    .filter_map(|id| self.drag_preview_row(id, level)),
            );
        }
        TabDragPreview { rows, count }
    }

    fn drag_preview_row(&self, id: TabId, level: usize) -> Option<TabPreviewRow> {
        let tab = self.tabs.get(&id)?;
        let depth = self.tree.ancestors(id).count().saturating_sub(level);
        Some(TabPreviewRow {
            id,
            depth,
            title: tab.display_title().clone(),
        })
    }
}

impl Render for TabDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .gap_1()
            .px(scaled_px(8.))
            .py(scaled_px(4.))
            .max_w(scaled_px(220.))
            .rounded(scaled_px(style::RADIUS))
            .bg(style::toolbar_bg())
            .text_color(style::active_fg())
            .text_size(style::tab_font())
            .when(self.count > 1, |preview| {
                preview.child(div().child(format!("{} tabs", self.count)))
            })
            .children(self.rows.iter().map(render_row))
    }
}

fn render_row(row: &TabPreviewRow) -> Stateful<Div> {
    let indent = row.depth.min(PREVIEW_MAX_DEPTH) as f32 * style::INDENT;
    div()
        .id(("drag-preview-tab", row.id as usize))
        .pl(scaled_px(indent))
        .truncate()
        .child(row.title.clone())
}
