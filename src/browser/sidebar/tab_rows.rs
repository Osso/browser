use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{
    Browser, DraggedTab, DropMarker, PanelId, Row, TabId, WheelZone, drop_line, mouse, scaled_px,
    style,
};

const TAB_LIST_END_HEIGHT: f32 = 64.;
pub(crate) const TAB_LIST_OVERDRAW: f32 = 64.;

struct VisibleRows {
    rows: Vec<Row>,
    swept: Vec<TabId>,
    inline: Option<TabId>,
    embedded_bar: bool,
}

impl Browser {
    pub(in crate::browser) fn resize_tab_rows(
        &self,
        appearance: &super::super::appearance::SidebarAppearance,
    ) {
        let previous = &self.sidebar_appearance;
        let pitch = scaled_px(appearance.row_pitch());
        if pitch == scaled_px(previous.row_pitch()) {
            return;
        }
        for list in [&self.commands.scroll, &self.sidebar_search.tab_list] {
            let top = list.logical_scroll_top();
            list.reset_with_uniform_height(list.item_count(), pitch);
            list.scroll_to(top);
        }
    }

    pub(super) fn render_tab_list(
        &self,
        panel: PanelId,
        inline: Option<TabId>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rows = match self.sidebar_search.needle() {
            Some(needle) => self.searched_tab_rows(panel, needle),
            None => self.tree.rows(panel),
        };
        let show_actions = !self.sidebar_is_previewing_or_filtering();
        let state = if show_actions {
            &self.commands.scroll
        } else {
            &self.sidebar_search.tab_list
        };
        let prefs = self.prefs.borrow();
        let show_bar = show_actions && prefs.bool("tabs.show_new_tab_buttons");
        let fixed_bar = show_bar && prefs.str("tabs.new_tab_bar_position") == "bottom";
        drop(prefs);
        let embedded_bar = show_bar && !fixed_bar;
        let footer_count = usize::from(show_actions) + usize::from(embedded_bar);
        let row_pitch = scaled_px(self.sidebar_appearance.row_pitch());
        resize_tab_list(state, rows.len() + footer_count, row_pitch);
        let height = self.tab_list_height(&rows, inline, show_actions, embedded_bar);
        let sticky = if show_actions {
            self.render_sticky_ancestors(&rows, cx)
        } else {
            Vec::new()
        };
        let visible = VisibleRows {
            rows,
            swept: self.ranged_tabs(),
            inline,
            embedded_bar,
        };
        let render = cx.processor(move |this, index, _, cx| {
            style::in_scheme(this.sidebar_appearance.dark, || {
                this.render_list_item(&visible, index, cx)
            })
        });
        let list = list(state.clone(), render)
            .flex_none()
            .h(height)
            .max_h_full();
        let body = v_flex()
            .id("tab-list")
            .relative()
            .flex_1()
            .min_h_0()
            .px(scaled_px(self.sidebar_appearance.margin))
            .child(capture_tab_wheel(cx))
            .child(list)
            .when(show_actions, |sidebar| {
                sidebar.child(self.render_tab_list_end("tab-list-tail", None, cx).flex_1())
            })
            .children(sticky)
            .children(self.sidebar_appearance.scrollbar(state));
        v_flex()
            .flex_1()
            .min_h_0()
            .child(body)
            .when(fixed_bar, |sidebar| {
                let margin = scaled_px(self.sidebar_appearance.margin);
                sidebar.child(
                    div()
                        .flex_none()
                        .px(margin)
                        .pb(margin)
                        .child(self.render_new_tab_bar(cx)),
                )
            })
    }

    fn tab_list_height(
        &self,
        rows: &[Row],
        inline: Option<TabId>,
        show_actions: bool,
        embedded_bar: bool,
    ) -> Pixels {
        let appearance = &self.sidebar_appearance;
        let row_pitch = appearance.row_pitch();
        let footer = if show_actions {
            TAB_LIST_END_HEIGHT
        } else {
            0.
        };
        let bar = if embedded_bar {
            self.new_tab_bar_height() + appearance.margin
        } else {
            0.
        };
        let footer = footer + bar;
        let row_count = rows.len() as f32 + self.row_motion.extra_rows();
        let height = scaled_px(row_count * row_pitch + footer);
        let visible_preview = inline.filter(|&id| rows.iter().any(|row| row.id == id));
        let preview = visible_preview.and_then(|id| self.inline_hover_height(id));
        height + preview.map_or(px(0.), |height| height + scaled_px(appearance.margin))
    }

    fn render_list_item(
        &self,
        visible: &VisibleRows,
        index: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let margin = scaled_px(self.sidebar_appearance.margin);
        if let Some(row) = visible.rows.get(index) {
            let in_sweep = visible.swept.contains(&row.id);
            let preview = visible
                .inline
                .filter(|&id| id == row.id)
                .and_then(|id| self.render_inline_hover(id, cx));
            let item = v_flex()
                .w_full()
                .items_stretch()
                .gap(margin)
                .pb(scaled_px(self.sidebar_appearance.row_gap()))
                .child(self.render_tab_row(&visible.rows, *row, in_sweep, cx))
                .children(preview);
            return v_flex()
                .w_full()
                .children(self.render_closed_rows(Some(row.id)))
                .child(self.grow_opened_row(row.id, item))
                .into_any_element();
        }
        let below_rows = (index == visible.rows.len()).then(|| self.render_closed_rows(None));
        v_flex()
            .w_full()
            .children(below_rows.into_iter().flatten())
            .child(self.render_list_footer(visible, index, cx))
            .into_any_element()
    }

    /// The new-tab bar, if it is in the list, and the area below the rows.
    fn render_list_footer(
        &self,
        visible: &VisibleRows,
        index: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if visible.embedded_bar && index == visible.rows.len() {
            return div()
                .pb(scaled_px(self.sidebar_appearance.margin))
                .child(self.render_new_tab_bar(cx))
                .into_any_element();
        }
        let end_marked = matches!(self.drop_marker, Some(DropMarker::End { .. }));
        let level = end_marked
            .then(|| self.marker_level(&visible.rows))
            .flatten();
        self.render_tab_list_end("tab-list-end", level, cx)
            .h(scaled_px(TAB_LIST_END_HEIGHT))
            .into_any_element()
    }

    fn render_tab_list_end(
        &self,
        id: &'static str,
        level: Option<usize>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let end = div()
            .id(id)
            .relative()
            .map(|area| mouse::register_blank_panel(area, cx))
            .when_some(level, |this, level| {
                this.child(drop_line(
                    level,
                    scaled_px(-self.sidebar_appearance.margin),
                    self.sidebar_appearance.accent_mark(),
                ))
            })
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<DraggedTab>, _, cx| {
                    if event.bounds.contains(&event.event.position) {
                        let level_offset = this.level_offset(event.event.position.x);
                        this.clear_drag_hover();
                        this.set_drop_marker(Some(DropMarker::End { level_offset }), cx);
                    }
                }),
            )
            .on_drop(cx.listener(|this, dragged: &DraggedTab, window, cx| {
                this.drop_tab(dragged, window, cx)
            }));
        #[cfg(any(feature = "panels", feature = "history", feature = "bookmarks"))]
        let end = self.register_end_transfer(end, cx);
        end
    }
}

fn resize_tab_list(state: &ListState, count: usize, row_pitch: Pixels) {
    let previous = state.item_count();
    if previous != count {
        let shared = previous.min(count);
        state.splice(shared..previous, count - shared);
        state.clone().with_uniform_item_height(row_pitch);
    }
}

fn capture_tab_wheel(cx: &Context<Browser>) -> impl IntoElement {
    let dispatch = cx.listener(|this, event: &ScrollEvent, window, cx| {
        this.sidebar_scroll(WheelZone::Tabs, event, window, cx);
    });
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |_, hitbox, window, _| {
            window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && hitbox.should_handle_scroll(window) {
                    dispatch(event, window, cx);
                }
            });
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

pub(crate) fn reveal_tab_list_item(list: &ListState, index: usize) {
    if list.bounds_for_item(index).is_some() {
        list.scroll_to_reveal_item(index);
    } else {
        list.scroll_to(ListOffset {
            item_ix: index,
            offset_in_item: px(0.),
        });
    }
}
