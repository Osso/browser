use super::*;
use style::scaled_px;

#[derive(Clone, Copy)]
enum Edge {
    Top,
    Bottom,
}

// Sidebery caps the “none” choice at 16 rows.
const MAX_STICKY_ANCESTORS: usize = 16;

impl Browser {
    pub(super) fn scroll_to_new_tab(&self, id: TabId) {
        let list_shown =
            self.sidebar_view == SidebarView::Tabs && !self.sidebar_is_previewing_or_filtering();
        let reveal_new_tab = self.prefs.borrow().bool("tabs.auto_scroll_to_new_tab");
        if !list_shown || !reveal_new_tab {
            return;
        }
        let rows = self.tree.rows(self.active_panel);
        if let Some(index) = rows.iter().position(|row| row.id == id) {
            self.commands.scroll.scroll_to_item(index);
        }
    }

    pub(super) fn render_sticky_ancestors(
        &self,
        rows: &[Row],
        inline_preview: Option<TabId>,
        cx: &mut Context<Self>,
    ) -> Vec<Stateful<Div>> {
        if self.tree.panel(self.active) != Some(self.active_panel) {
            return Vec::new();
        }
        let candidates = self.sticky_candidates();
        let row_layout = self.prefs.borrow().str("tabs.sticky_ancestors_layout") == "row";
        let preview = inline_preview.and_then(|id| rows.iter().position(|row| row.id == id));
        let (top, bottom) = self.sticky_rows(rows, candidates, preview);
        [(Edge::Top, top), (Edge::Bottom, bottom)]
            .into_iter()
            .filter(|(_, ancestors)| !ancestors.is_empty())
            .map(|(edge, ancestors)| self.render_sticky_edge(edge, &ancestors, row_layout, cx))
            .collect()
    }

    fn sticky_candidates(&self) -> Vec<TabId> {
        let prefs = self.prefs.borrow();
        let limit = if prefs.bool("tabs.sticky_ancestors") {
            prefs
                .str("tabs.sticky_ancestors_limit")
                .parse()
                .unwrap_or(MAX_STICKY_ANCESTORS)
        } else {
            0
        };
        let mut tabs: Vec<_> = self.tree.ancestors(self.active).take(limit).collect();
        tabs.reverse();
        if prefs.bool("tabs.sticky_active_tab") {
            tabs.push(self.active);
        }
        tabs
    }

    fn sticky_rows(
        &self,
        rows: &[Row],
        tabs: Vec<TabId>,
        preview: Option<usize>,
    ) -> (Vec<TabId>, Vec<TabId>) {
        let viewport = self.commands.scroll.bounds();
        let offset = self.commands.scroll.offset().y;
        let above = |index| {
            self.commands
                .scroll
                .bounds_for_item(index)
                .is_some_and(|row| row.top() + offset < viewport.top())
        };
        let below = |index| {
            self.commands
                .scroll
                .bounds_for_item(index)
                .is_some_and(|row| row.bottom() + offset > viewport.bottom())
        };
        let indexed = tabs.into_iter().filter_map(|id| {
            rows.iter().position(|row| row.id == id).map(|index| {
                let added = usize::from(preview.is_some_and(|preview| preview < index));
                (id, index + added)
            })
        });
        let top = indexed
            .clone()
            .filter(|(_, index)| above(*index))
            .map(|(id, _)| id)
            .collect();
        let bottom = indexed
            .filter(|(_, index)| below(*index))
            .map(|(id, _)| id)
            .collect();
        (top, bottom)
    }

    fn render_sticky_edge(
        &self,
        edge: Edge,
        ids: &[TabId],
        row_layout: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(match edge {
                Edge::Top => "sticky-tabs-top",
                Edge::Bottom => "sticky-tabs-bottom",
            })
            .occlude()
            .absolute()
            .left(scaled_px(style::MARGIN))
            .right(scaled_px(style::MARGIN))
            .map(|stack| match edge {
                Edge::Top => stack.top_0(),
                Edge::Bottom => stack.bottom_0(),
            })
            .flex()
            .when(!row_layout, |stack| stack.flex_col())
            .bg(style::toolbar_bg())
            .shadow_md()
            .children(ids.iter().filter_map(|id| self.render_sticky_tab(*id, cx)))
    }

    fn render_sticky_tab(&self, id: TabId, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let tab = self.tabs.get(&id)?;
        Some(
            div()
                .id(("sticky-ancestor", id as usize))
                .flex_1()
                .min_w_0()
                .h(scaled_px(self.sidebar_appearance.row_height()))
                .px(scaled_px(style::TAB_PADDING))
                .truncate()
                .line_height(scaled_px(self.sidebar_appearance.row_height()))
                .hover(|tab| tab.bg(style::hover_overlay()))
                .child(tab.display_title().clone())
                .on_click(cx.listener(move |this, _, window, cx| this.select_tab(id, window, cx))),
        )
    }
}
