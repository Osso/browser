//! The Sidebery-style sidebar: panel nav bar, pinned tabs, the active
//! panel's tab tree, the new-tab bar, and tab drag and drop.

use std::time::Duration;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::appearance::SidebarAppearance;
use super::bookmarks_panel::BOOKMARKS_NAV;
use super::mouse::{self, WheelZone};
use super::sidebar_search::{Destination, ResultKey, result_style};
use super::style::{self, PanelColor, icon, scaled_px};
use super::tab_adornments::{badge_mark, color_layer, unread_mark, urgent_dot};
use super::tab_menu::Target;
use super::{Browser, SidebarView, TabState};
use crate::containers::ContainerColor;
use crate::engine::TabId;
use crate::tabs::{PanelId, Placement, Row, Zone};

/// One sidebar panel.
pub struct Panel {
    pub id: &'static str,
    pub name: &'static str,
    pub color: PanelColor,
    pub icon: &'static [u8],
    /// The panel's extra new-tab button opens this page.
    pub home: Option<&'static str>,
}

/// The user's Sidebery panels, in nav-bar order.
pub const PANELS: &[Panel] = &[
    Panel {
        id: "tabs",
        name: "Tabs",
        color: PanelColor::Blue,
        icon: icon::SEARCH,
        home: None,
    },
    Panel {
        id: "reddit",
        name: "Reddit",
        color: PanelColor::Purple,
        icon: icon::TABS,
        home: Some("https://reddit.com"),
    },
    Panel {
        id: "youtube",
        name: "Youtube",
        color: PanelColor::Red,
        icon: icon::PLAY,
        home: Some("https://youtube.com"),
    },
    Panel {
        id: "globalcomix",
        name: "Globalcomix",
        color: PanelColor::Blue,
        icon: icon::CODE,
        home: None,
    },
];

/// The value carried while a tab is dragged.
#[derive(Clone, Copy, Debug)]
pub struct DraggedTab(pub TabId);

/// Where a dragged tab would land, shown as a marker.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DropMarker {
    /// Relative to a visible row of the active panel.
    Row {
        row: usize,
        zone: Zone,
        level_offset: i32,
    },
    /// Below the last row.
    End { level_offset: i32 },
    /// Into the pinned tabs.
    Pinned,
}

/// Draws the dragged tab's title next to the pointer.
pub struct DragPreview {
    title: SharedString,
}

impl Render for DragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(scaled_px(8.))
            .py(scaled_px(4.))
            .max_w(scaled_px(220.))
            .truncate()
            .rounded(scaled_px(style::RADIUS))
            .bg(style::toolbar_bg())
            .text_color(style::active_fg())
            .text_size(style::tab_font())
            .child(self.title.clone())
    }
}

/// The zone of a row the pointer is in: upper quarter, middle half, lower
/// quarter (Sidebery's `top`/`bottom` slot bounds).
fn zone_at(bounds: Bounds<Pixels>, y: Pixels) -> Zone {
    let fraction = (y - bounds.origin.y) / bounds.size.height;
    if fraction < 0.25 {
        Zone::Before
    } else if fraction < 0.75 {
        Zone::Inside
    } else {
        Zone::After
    }
}

fn selection_outline(active: bool) -> Div {
    div()
        .absolute()
        .inset_0()
        .rounded(scaled_px(style::RADIUS))
        .bg(style::active_bg())
        .border(scaled_px(if active { 2. } else { 1. }))
        .border_color(style::accent())
}

fn tab_color_mark(color: u32) -> Div {
    div()
        .absolute()
        .left_0()
        .top(scaled_px(style::RADIUS))
        .bottom(scaled_px(style::RADIUS))
        .w(scaled_px(2.))
        .rounded_full()
        .bg(rgb(color))
}

/// An SVG icon. GPUI paints an SVG with its own text colour, not the
/// parent's.
fn icon_svg(data: &'static [u8], size: f32, color: impl Into<Hsla>) -> Svg {
    svg()
        .data(data)
        .size(scaled_px(size))
        .flex_none()
        .text_color(color)
}

const TAB_LIST_END_HEIGHT: f32 = 64.;

impl Browser {
    pub(super) fn render_sidebar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let appearance = &self.sidebar_appearance;
        let inline = self.inline_hover_id(window.viewport_size());
        v_flex_full()
            .w(scaled_px(style::SIDEBAR_WIDTH))
            .pt(scaled_px(style::SIDEBAR_TOP))
            .flex_none()
            .relative()
            .bg(appearance.frame_bg())
            .text_color(appearance.frame_fg())
            .text_size(style::tab_font())
            .id("sidebar")
            .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                if !hovered {
                    this.apply_preselection(window, cx);
                }
            }))
            .when_some(appearance.font.clone(), |this, font| this.font_family(font))
            .child(self.render_nav_bar(cx))
            .when(
                !matches!(self.sidebar_destination(), Destination::Tabs(_)),
                |sidebar| {
                    sidebar.on_scroll(cx.listener(|this, event, window, cx| {
                        this.sidebar_scroll(WheelZone::OtherPanel, event, window, cx);
                    }))
                },
            )
            .when(self.sidebar_search_visible(), |this| {
                this.child(self.render_sidebar_search(cx))
            })
            .map(|this| match self.sidebar_destination() {
                Destination::Tabs(panel) => this
                    .child(self.render_pinned_bar(cx))
                    .children(
                        inline
                            .filter(|id| self.tree.is_pinned(*id))
                            .and_then(|id| self.render_inline_hover(id)),
                    )
                    .child(self.render_tab_list(panel, inline, cx)),
                Destination::History => this.child(self.history_panel.clone()),
                Destination::Bookmarks => this.child(self.render_bookmarks_panel(cx)),
            })
            .children(self.render_sidebar_notices(cx))
            .when(self.hidden_panels_open, |this| {
                this.child(self.render_hidden_panels(cx))
            })
    }

    /// Panels with tabs, plus the active one (Sidebery `hideEmptyPanels`).
    pub(super) fn panel_shown(&self, panel: PanelId) -> bool {
        if self.manually_hidden_panels[panel] {
            return false;
        }
        panel == self.active_panel
            || self.sidebar_destination() == Destination::Tabs(panel)
            || self.tree.count(panel) > 0
            || !self.prefs.borrow().bool("sidebar.hide_empty_panels")
    }

    fn render_nav_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let shown: Vec<_> = (0..PANELS.len())
            .filter(|&panel| self.panel_shown(panel))
            .collect();
        let hidden_exists = shown.len() < PANELS.len();
        let panel_buttons = shown.len() + usize::from(hidden_exists);
        let (panel_width, control_width) = nav_button_widths(panel_buttons);
        let fit_panel = |button: Stateful<Div>| button.w(scaled_px(panel_width));
        let fit_control = |button: Stateful<Div>| button.w(scaled_px(control_width));
        nav_bar_frame(&self.sidebar_appearance)
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                this.sidebar_scroll(WheelZone::Navigation, event, window, cx)
            }))
            .children(
                shown
                    .into_iter()
                    .map(|panel| fit_panel(self.render_panel_button(panel, cx))),
            )
            .when(hidden_exists, |this| {
                this.child(fit_panel(self.render_hidden_panels_toggle(cx)))
            })
            .child(fit_control(self.render_bookmarks_button(cx)))
            .child(div().flex_1())
            .child(fit_control(self.render_history_button(cx)))
            .child(div().w(scaled_px(style::NAV_CONTROL_SPACER)).flex_none())
            .child(fit_control(self.render_settings_button(cx)))
    }

    fn render_hidden_panels_toggle(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        nav_button(
            &self.sidebar_appearance,
            "hidden-panels",
            icon::EXPAND,
            self.sidebar_appearance.toolbar_fg(),
            self.hidden_panels_open,
        )
        .when(!self.hidden_panels_open, |button| {
            button.on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.hidden_panels_open = true;
                    cx.notify();
                }),
            )
        })
    }

    fn render_bookmarks_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        nav_button(
            &self.sidebar_appearance,
            "bookmarks",
            BOOKMARKS_NAV,
            self.sidebar_appearance.toolbar_fg(),
            self.sidebar_destination() == Destination::Bookmarks,
        )
        .tooltip(|window, cx| {
            gpui_kit::component::tooltip::Tooltip::new("Bookmarks").build(window, cx)
        })
        .on_click(cx.listener(|this, _, window, cx| {
            this.toggle_sidebar_view(SidebarView::Bookmarks, window, cx)
        }))
    }

    fn render_history_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let active = self.sidebar_destination() == Destination::History;
        nav_button(
            &self.sidebar_appearance,
            "history",
            icon::CLOCK,
            if active {
                self.sidebar_appearance.toolbar_fg()
            } else {
                rgb(0x6c6c6c)
            },
            active,
        )
        .on_click(cx.listener(|this, _, window, cx| this.toggle_history(window, cx)))
    }

    fn render_settings_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        nav_button(
            &self.sidebar_appearance,
            "settings",
            icon::SETTINGS,
            self.sidebar_appearance.toolbar_fg(),
            false,
        )
        .on_click(cx.listener(|this, _, window, cx| this.open_config(window, cx)))
    }

    fn render_panel_button(&self, panel: PanelId, cx: &mut Context<Self>) -> Stateful<Div> {
        let active = self.sidebar_destination() == Destination::Tabs(panel);
        let count = if let Some(needle) = self.sidebar_search.needle().filter(|_| active) {
            self.searched_tab_rows(panel, needle)
                .iter()
                .filter(|row| self.tab_matches_search(row.id, needle))
                .count()
        } else {
            self.tree.count(panel)
        };
        nav_button(
            &self.sidebar_appearance,
            ("panel", panel),
            PANELS[panel].icon,
            PANELS[panel].color.rgb(),
            active,
        )
        .when(self.commands.selected_panel == Some(panel), |button| {
            button.border_1().border_color(style::accent())
        })
        .child(
            div()
                .absolute()
                .top_0()
                .right_0()
                .text_size(scaled_px(style::NAV_COUNT_FONT))
                .line_height(scaled_px(style::NAV_COUNT_LINE))
                .font_weight(FontWeight::MEDIUM)
                .text_color(self.sidebar_appearance.frame_fg())
                .when(count == 0, |this| this.opacity(0.5))
                .child(count.to_string()),
        )
        .when(self.panel_has_urgent_badge(panel), |button| {
            button.child(urgent_dot())
        })
        .drag_over::<DraggedTab>(|style, _, _, _| style.border_1().border_color(style::accent()))
        .on_drop(cx.listener(move |this, dragged: &DraggedTab, window, cx| {
            this.move_tab_to_panel(dragged.0, panel, window, cx)
        }))
        .on_mouse_up(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseUpEvent, window, cx| {
                this.open_tab_menu(Target::Panel(panel), event.position, window, cx);
            }),
        )
        .on_click(
            cx.listener(move |this, _, window, cx| this.panel_button_click(panel, window, cx)),
        )
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |this, _, window, cx| {
                this.panel_button_middle(panel, window, cx);
            }),
        )
    }

    fn render_hidden_panels(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .id("hidden-panels")
            .absolute()
            .top(scaled_px(style::SIDEBAR_TOP + style::NAV_HEIGHT))
            .left(scaled_px(style::MARGIN))
            .p(scaled_px(style::MARGIN))
            .gap(scaled_px(style::MARGIN))
            .rounded(scaled_px(style::RADIUS + style::MARGIN))
            .bg(style::toolbar_bg())
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                this.hidden_panels_open = false;
                cx.notify();
            }))
            .children(
                (0..PANELS.len())
                    .filter(|panel| !self.panel_shown(*panel))
                    .map(|panel| self.render_hidden_panel_row(panel, cx)),
            )
    }

    fn render_hidden_panel_row(&self, panel: PanelId, cx: &mut Context<Self>) -> Stateful<Div> {
        h_flex()
            .id(("hidden-panel", panel))
            .h(scaled_px(style::NAV_BUTTON))
            .pr(scaled_px(12.))
            .gap(scaled_px(7.))
            .rounded(scaled_px(style::RADIUS))
            .hover(|row| row.bg(style::hover_overlay()))
            .text_color(PANELS[panel].color.rgb())
            .child(div().w(scaled_px(7.)))
            .child(icon_svg(PANELS[panel].icon, 16., PANELS[panel].color.rgb()))
            .child(PANELS[panel].name)
            .on_click(cx.listener(move |this, _, window, cx| {
                this.hidden_panels_open = false;
                this.manually_hidden_panels[panel] = false;
                this.session_changed(cx);
                this.select_panel(panel, window, cx)
            }))
    }

    fn render_pinned_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let pinned = self.tree.pinned();
        let dragging = cx.has_active_drag();
        let marked = self.drop_marker == Some(DropMarker::Pinned);
        h_flex()
            .id("pinned-bar")
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                this.sidebar_scroll(WheelZone::Pinned, event, window, cx);
            }))
            .flex_none()
            .flex_wrap()
            .gap(scaled_px(style::GRID_GAP))
            .px(scaled_px(style::GRID_INSET))
            .when(!pinned.is_empty() || dragging, |this| {
                this.pb(scaled_px(style::GRID_GAP))
            })
            .children(pinned.into_iter().map(|id| self.render_pinned_tab(id, cx)))
            .when(dragging, |this| {
                this.child(
                    div()
                        .size(scaled_px(style::PINNED_SIZE))
                        .rounded(scaled_px(style::RADIUS))
                        .border_1()
                        .border_dashed()
                        .border_color(if marked {
                            style::accent()
                        } else {
                            style::indent_line()
                        }),
                )
            })
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<DraggedTab>, _, cx| {
                    if event.bounds.contains(&event.event.position) {
                        this.set_drop_marker(Some(DropMarker::Pinned), cx);
                    }
                }),
            )
            .on_drop(cx.listener(|this, dragged: &DraggedTab, window, cx| {
                this.drop_tab(dragged.0, window, cx)
            }))
    }

    fn render_pinned_tab(&self, id: TabId, cx: &mut Context<Self>) -> Stateful<Div> {
        let active = id == self.active;
        let panel = self.tree.panel(id).unwrap_or(0);
        let tab = self.tabs.get(&id);
        let appearance = &self.sidebar_appearance;
        self.tab_plate(id, tab, active)
            .id(("pinned", id as usize))
            .size(scaled_px(style::PINNED_SIZE))
            .flex_none()
            .when(self.mouse.preselected == Some(id), |this| {
                this.border_1().border_color(style::accent())
            })
            .child(pinned_favicon(appearance, tab, active))
            .child(pinned_stripe(
                self.tab_container_color(tab)
                    .unwrap_or_else(|| PANELS[panel].color.rgb()),
            ))
            .when_some(tab.and_then(|tab| tab.color), |tile, color| {
                tile.child(tab_color_mark(color))
            })
            .when_some(tab.filter(|t| t.playing || t.muted), |this, tab| {
                this.child(pinned_audio_badge(appearance, tab))
            })
            .when(self.selection.contains(id), |tile| {
                tile.child(selection_outline(active))
            })
            .children(self.render_tab_adornments(id, tab, true))
            .map(|this| self.register_tab_interactions(this, id, cx))
    }

    pub(super) fn tab_container_color(&self, tab: Option<&TabState>) -> Option<Rgba> {
        let id = tab?.container.as_ref()?;
        let container = self.containers.find(id)?;
        Some(container_color(container.color))
    }

    fn register_tab_interactions(
        &self,
        tab: Stateful<Div>,
        id: TabId,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        tab.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                this.tab_press(id, event, window, cx);
            }),
        )
        .on_mouse_down(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                this.tab_press(id, event, window, cx);
            }),
        )
        .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
            this.tab_click(id, event, window, cx)
        }))
        .on_mouse_down(
            MouseButton::Middle,
            cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                this.tab_middle_press(id, event, window, cx);
            }),
        )
        .on_mouse_up(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseUpEvent, window, cx| {
                this.tab_right_release(id, event, window, cx);
            }),
        )
        .on_mouse_move(cx.listener(move |this, event: &MouseMoveEvent, _, cx| {
            this.extend_close_range(id, event, cx)
        }))
        .when(!self.sidebar_is_previewing_or_filtering(), |tab| {
            tab.on_drag(DraggedTab(id), self.drag_preview(id))
                .map(|row| self.register_tab_hover(row, id, cx))
        })
    }

    pub(super) fn click_tab(
        &mut self,
        id: TabId,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if modifiers.control {
            self.selection.toggle(&self.tree, id);
        } else if modifiers.shift {
            self.selection.select_range(&self.tree, self.active, id);
        } else {
            if !self.commands.selection_locked {
                self.selection.clear();
            }
            if !self.tree.is_pinned(id) {
                self.finish_tab_search_switch(id, window, cx);
            }
            self.select_tab(id, window, cx);
        }
        cx.notify();
    }

    fn render_tab_list(
        &self,
        panel: PanelId,
        inline: Option<TabId>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let needle = self.sidebar_search.needle();
        let scroll = if needle.is_some() {
            &self.sidebar_search.scroll
        } else {
            &self.commands.scroll
        };
        let rows = match needle {
            Some(needle) => self.searched_tab_rows(panel, needle),
            None => self.tree.rows(panel),
        };
        let list = self.render_tab_scroll_area(&rows, inline, scroll, needle.is_some(), cx);
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .child(list)
            .child(self.sidebar_appearance.scrollbar(scroll))
    }

    fn render_tab_scroll_area(
        &self,
        rows: &[Row],
        inline: Option<TabId>,
        scroll: &ScrollHandle,
        filtered: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let margin = scaled_px(self.sidebar_appearance.margin);
        let swept = self.ranged_tabs();
        v_flex()
            .id(("tab-list", usize::from(filtered)))
            .size_full()
            .min_h_0()
            .overflow_y_scroll()
            .track_scroll(scroll)
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                this.sidebar_scroll(WheelZone::Tabs, event, window, cx);
            }))
            .px(margin)
            .gap(margin)
            .children(rows.iter().enumerate().flat_map(|(index, row)| {
                let row_element = self
                    .render_tab_row(rows, index, *row, swept.contains(&row.id), cx)
                    .into_any_element();
                let preview = inline
                    .filter(|id| *id == row.id)
                    .and_then(|id| self.render_inline_hover(id))
                    .map(IntoElement::into_any_element);
                std::iter::once(row_element).chain(preview)
            }))
            .when(!self.sidebar_is_previewing_or_filtering(), |list| {
                list.child(self.render_new_tab_bar(cx))
                    .child(self.render_tab_list_end(rows, cx))
            })
    }

    fn render_tab_list_end(&self, rows: &[Row], cx: &mut Context<Self>) -> Stateful<Div> {
        let end_marked = matches!(self.drop_marker, Some(DropMarker::End { .. }));
        let end_level = end_marked.then(|| self.marker_level(rows)).flatten();
        div()
            .id("tab-list-end")
            .relative()
            .flex_1()
            .min_h(scaled_px(64.))
            .map(|area| mouse::register_blank_panel(area, cx))
            .when_some(end_level, |this, level| {
                this.child(drop_line(level, scaled_px(-self.sidebar_appearance.margin)))
            })
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<DraggedTab>, _, cx| {
                    if event.bounds.contains(&event.event.position) {
                        let level_offset = this.level_offset(event.event.position.x);
                        this.set_drop_marker(Some(DropMarker::End { level_offset }), cx);
                    }
                }),
            )
            .on_drop(cx.listener(|this, dragged: &DraggedTab, window, cx| {
                this.drop_tab(dragged.0, window, cx)
            }))
    }

    fn render_tab_row(
        &self,
        rows: &[Row],
        index: usize,
        row: Row,
        swept: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = row.id;
        let active = id == self.active;
        let tab = self.tabs.get(&id);
        let marker = self.row_marker(index);
        let marker_level = marker.and_then(|_| self.marker_level(rows));
        let appearance = &self.sidebar_appearance;
        div()
            .id(("tab", id as usize))
            .group("tab-row")
            .relative()
            .flex_none()
            .h(scaled_px(appearance.row_height()))
            .pl(scaled_px(row.level as f32 * style::INDENT))
            .children((0..row.level).map(|depth| level_line(appearance, row.level, depth)))
            .child(self.render_tab_body(row, active, tab, marker == Some(Zone::Inside), cx))
            .when(swept || self.mouse.preselected == Some(id), |this| {
                this.border_1().border_color(style::accent())
            })
            .when_some(marker.zip(marker_level), |this, (zone, level)| match zone {
                Zone::Before => this.child(drop_line(level, scaled_px(-appearance.margin))),
                Zone::After => this.child(drop_line(level, scaled_px(appearance.row_height()))),
                Zone::Inside => this,
            })
            .map(|this| self.register_tab_interactions(this, id, cx))
            .on_drag_move(cx.listener(
                move |this, event: &DragMoveEvent<DraggedTab>, window, cx| {
                    this.update_row_drag_marker(index, id, event, window, cx);
                },
            ))
            .on_drop(cx.listener(|this, dragged: &DraggedTab, window, cx| {
                this.drop_tab(dragged.0, window, cx)
            }))
    }

    fn update_row_drag_marker(
        &mut self,
        index: usize,
        id: TabId,
        event: &DragMoveEvent<DraggedTab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let position = event.event.position;
        if !event.bounds.contains(&position) {
            return;
        }
        let zone = zone_at(event.bounds, position.y);
        let level_offset = self.level_offset(position.x);
        let marker = DropMarker::Row {
            row: index,
            zone,
            level_offset,
        };
        if self.drop_marker == Some(marker) {
            return;
        }
        self.set_drop_marker(Some(marker), cx);
        if zone == Zone::Inside {
            self.activate_after_hover(id, window, cx);
        }
    }

    fn render_tab_body(
        &self,
        row: Row,
        active: bool,
        tab: Option<&TabState>,
        drop_inside: bool,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = row.id;
        let audible = tab.is_some_and(|t| t.playing || t.muted);
        let body = self
            .tab_plate(id, tab, active)
            .id(("tab-result", id as usize))
            .size_full()
            .when(self.selection.contains(id), |body| {
                body.child(selection_outline(active))
            })
            .when(drop_inside, |this| {
                this.border_1().border_color(style::accent())
            })
            .child(self.render_tab_favicon(row, active, tab, cx))
            .when_some(tab.filter(|_| audible), |this, tab| {
                this.child(self.render_audio_button(id, tab, cx))
            })
            .child(self.render_tab_title(id, tab, audible))
            .when_some(tab.and_then(|tab| tab.color), |body, color| {
                body.child(tab_color_mark(color))
            })
            .children(self.render_tab_adornments(id, tab, false))
            .when(row.folded && self.branch_has_urgent_badge(id), |body| {
                body.child(urgent_dot().left(scaled_px(11.)))
            })
            .child(self.render_close_button(id, cx))
            .children(self.tab_indicator(tab, row.panel));
        self.style_tab_search_result(id, body)
    }

    fn style_tab_search_result(&self, id: TabId, body: Stateful<Div>) -> Stateful<Div> {
        let needle = self.sidebar_search.needle();
        let matched = needle.is_some_and(|needle| self.tab_matches_search(id, needle));
        let selected = self.sidebar_search.selected(&ResultKey::Tab(id));
        result_style(body, matched, selected)
    }

    fn tab_plate(&self, id: TabId, tab: Option<&TabState>, active: bool) -> Div {
        let appearance = &self.sidebar_appearance;
        div()
            .relative()
            .rounded(scaled_px(appearance.radius))
            .when(appearance.plain && !active, |plate| {
                plate.bg(appearance.toolbar_bg())
            })
            .when(active, |plate| {
                plate
                    .bg(appearance.active_bg())
                    .text_color(appearance.tab_fg(true))
                    .shadow(active_tab_shadow())
            })
            .when(!active, |plate| {
                plate.hover(|style| style.bg(appearance.hover_overlay()))
            })
            .when_some(self.tab_color(id, tab), |plate, color| {
                plate.child(color_layer(
                    color,
                    appearance.dark,
                    active,
                    appearance.radius,
                ))
            })
    }

    fn render_tab_adornments(
        &self,
        id: TabId,
        tab: Option<&TabState>,
        pinned: bool,
    ) -> impl Iterator<Item = Div> {
        let unread = tab.is_some_and(|tab| tab.adornments.unread);
        let unread = unread.then(|| unread_mark(self.sidebar_appearance.tab_fg(false)));
        let badge = self.tab_badge(id).map(|badge| badge_mark(badge, pinned));
        unread.into_iter().chain(badge)
    }

    fn tab_indicator(&self, tab: Option<&TabState>, panel: PanelId) -> Option<Div> {
        const CONTAINER_WIDTH: f32 = 3.;
        const PANEL_WIDTH: f32 = 2.;
        if let Some(color) = self.tab_container_color(tab) {
            return Some(tab_stripe(color, CONTAINER_WIDTH));
        }
        (panel != 0).then(|| tab_stripe(PANELS[panel].color.rgb(), PANEL_WIDTH))
    }

    fn render_tab_title(&self, id: TabId, tab: Option<&TabState>, audible: bool) -> Div {
        let title_indent = if audible {
            style::FAVICON - 1.0 + style::AUDIO_BUTTON
        } else {
            style::FAVICON - 1.0 + style::FAV_MARGIN + style::TAB_PADDING
        };
        div()
            .absolute()
            .top(scaled_px(
                style::TAB_PADDING
                    + style::TITLE_PADDING
                    + self.sidebar_appearance.height_delta / 2.0,
            ))
            .left(scaled_px(
                style::TAB_PADDING + style::FAV_MARGIN + title_indent,
            ))
            .right(scaled_px(style::TAB_PADDING * 2.0))
            .group_hover("tab-row", |s| s.right(scaled_px(style::TAB_HEIGHT)))
            .line_height(scaled_px(style::TITLE_LINE))
            .truncate()
            .map(|title| match self.render_title_edit(id) {
                Some(input) => title.child(input),
                None => title
                    .when(self.is_unloaded(id), |title| {
                        title.opacity(style::UNLOADED_TITLE_OPACITY)
                    })
                    .child(
                        tab.map_or_else(SharedString::default, |tab| tab.display_title().clone()),
                    ),
            })
    }

    /// The favicon; on a parent it also folds and unfolds the branch.
    fn render_tab_favicon(
        &self,
        row: Row,
        active: bool,
        tab: Option<&TabState>,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let id = row.id;
        let offset = style::TAB_PADDING + style::FAV_MARGIN;
        let filtering = self.sidebar_search.needle().is_some();
        let folded = row.folded && !filtering;
        let appearance = &self.sidebar_appearance;
        div()
            .id(("favicon", id as usize))
            .absolute()
            .top(scaled_px(offset + appearance.height_delta / 2.0))
            .left(scaled_px(offset))
            .size(scaled_px(style::FAVICON))
            .group("favicon")
            .child(favicon_box(appearance, tab, active, folded, style::FAVICON))
            .when(row.is_parent && !filtering, |this| {
                this.child(fold_icon(row.folded, appearance.tab_fg(active)))
                    .on_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                        let modifiers = event.modifiers();
                        if !modifiers.control && !modifiers.shift {
                            cx.stop_propagation();
                            this.toggle_fold(id, cx);
                        }
                    }))
            })
            .when(folded && row.branch_len > 0, |this| {
                this.child(render_folded_count(row.branch_len))
            })
    }

    fn render_audio_button(
        &self,
        id: TabId,
        tab: &TabState,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let size = style::AUDIO_BUTTON;
        div()
            .id(("audio", id as usize))
            .absolute()
            .top(scaled_px(
                style::TAB_PADDING + (style::TITLE_LINE + style::TITLE_PADDING * 2.0 - size) / 2.0,
            ))
            .left(scaled_px(
                style::TAB_PADDING + style::FAVICON + style::FAV_MARGIN,
            ))
            .size(scaled_px(size))
            .flex()
            .items_center()
            .justify_center()
            .rounded(scaled_px(style::RADIUS))
            .hover(|s| s.bg(style::with_opacity(style::active_fg(), 0.12)))
            .child(icon_svg(
                if tab.muted { icon::MUTE } else { icon::LOUD },
                style::AUDIO_ICON_SIZE,
                self.sidebar_appearance.tab_fg(id == self.active),
            ))
            .on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_mute(id, cx);
            }))
    }

    fn render_close_button(&self, id: TabId, cx: &mut Context<Self>) -> impl IntoElement {
        let size = self.sidebar_appearance.row_height() - style::CLOSE_MARGIN * 2.0;
        div()
            .id(("close", id as usize))
            .absolute()
            .top(scaled_px(style::CLOSE_MARGIN))
            .right(scaled_px(style::CLOSE_MARGIN))
            .size(scaled_px(size))
            .flex()
            .items_center()
            .justify_center()
            .rounded(scaled_px(style::RADIUS - style::CLOSE_MARGIN))
            .invisible()
            .group_hover("tab-row", |s| s.visible())
            .hover(|s| s.bg(style::hover_overlay()))
            .child(
                icon_svg(
                    icon::CLOSE,
                    18.,
                    self.sidebar_appearance.tab_fg(id == self.active),
                )
                .opacity(0.7),
            )
            .map(|button| mouse::register_close_button(button, id, cx))
    }

    /// Sidebery's new-tab bar after the tabs: a wide "+" and the panel's
    /// own page button. Middle-click on "+" opens a child of the active tab.
    fn render_new_tab_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let panel = self.active_panel;
        h_flex()
            .flex_none()
            .gap(scaled_px(style::MARGIN))
            .child(
                new_tab_button("new-tab", icon::PLUS, self.sidebar_appearance.frame_fg())
                    .flex_1()
                    .on_click(
                        cx.listener(|this, _, window, cx| this.new_tab(&super::NewTab, window, cx)),
                    )
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(|this, _, window, cx| {
                            this.new_tab_button_middle(None, window, cx)
                        }),
                    ),
            )
            .when_some(PANELS[panel].home, |this, home| {
                this.child(
                    new_tab_button(
                        "new-tab-home",
                        PANELS[panel].icon,
                        PANELS[panel].color.rgb(),
                    )
                    .w(scaled_px(style::NEW_TAB_BUTTON))
                    .on_mouse_down(
                        MouseButton::Middle,
                        cx.listener(move |this, _, window, cx| {
                            this.new_tab_button_middle(Some(home), window, cx);
                        }),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_tab(panel, Placement::PanelStart, Some(home.into()), window, cx)
                    })),
                )
            })
    }

    fn drag_preview(
        &self,
        id: TabId,
    ) -> impl Fn(&DraggedTab, Point<Pixels>, &mut Window, &mut App) -> Entity<DragPreview> + 'static
    {
        let title = self
            .tabs
            .get(&id)
            .map_or_else(SharedString::default, |t| t.display_title().clone());
        move |_, _, _, cx| {
            let title = title.clone();
            cx.new(|_| DragPreview { title })
        }
    }

    /// Whole tree levels the pointer moved left of where the drag started.
    fn level_offset(&self, x: Pixels) -> i32 {
        ((x - self.press_x) / scaled_px(style::DROP_LEVEL_STEP)) as i32
    }

    /// The marker's zone if it points at row `index`.
    fn row_marker(&self, index: usize) -> Option<Zone> {
        match self.drop_marker {
            Some(DropMarker::Row { row, zone, .. }) if row == index => Some(zone),
            _ => None,
        }
    }

    /// The tree level a drop at the current marker would get.
    fn marker_level(&self, rows: &[Row]) -> Option<usize> {
        let drop = self.marker_drop(rows)?;
        Some(match drop.parent {
            Some(parent) => rows.iter().find(|r| r.id == parent)?.level + 1,
            None => 0,
        })
    }
}

fn render_folded_count(branch_len: usize) -> Div {
    div()
        .absolute()
        .right(scaled_px(-2.))
        .bottom(scaled_px(-6.))
        .text_size(style::count_font())
        .line_height(scaled_px(10.))
        .child(branch_len.to_string())
}

fn container_color(color: ContainerColor) -> Rgba {
    // Sidebery's palette for a dark toolbar.
    const BLUE: u32 = 0x37adff;
    const TURQUOISE: u32 = 0x00c79a;
    const GREEN: u32 = 0x51cd00;
    const YELLOW: u32 = 0xffcb00;
    const ORANGE: u32 = 0xff9f00;
    const RED: u32 = 0xff613d;
    const PINK: u32 = 0xff4bda;
    const PURPLE: u32 = 0xc071fc;
    match color {
        ContainerColor::Blue => rgb(BLUE),
        ContainerColor::Turquoise => rgb(TURQUOISE),
        ContainerColor::Green => rgb(GREEN),
        ContainerColor::Yellow => rgb(YELLOW),
        ContainerColor::Orange => rgb(ORANGE),
        ContainerColor::Red => rgb(RED),
        ContainerColor::Pink => rgb(PINK),
        ContainerColor::Purple => rgb(PURPLE),
        ContainerColor::Toolbar => style::toolbar_fg(),
    }
}

fn tab_stripe(color: Rgba, width: f32) -> Div {
    div()
        .absolute()
        .right_0()
        .top(scaled_px(style::RADIUS))
        .w(scaled_px(width))
        .h(scaled_px(style::TAB_HEIGHT - style::RADIUS * 2.0))
        .bg(color)
}

fn pinned_stripe(color: Rgba) -> Div {
    div()
        .absolute()
        .bottom(scaled_px(1.))
        .left(scaled_px((style::PINNED_SIZE - style::PINNED_STRIPE) / 2.0))
        .w(scaled_px(style::PINNED_STRIPE))
        .h(scaled_px(2.))
        .bg(color)
}

fn v_flex_full() -> Div {
    div().flex().flex_col().h_full()
}

fn nav_bar_frame(appearance: &SidebarAppearance) -> Stateful<Div> {
    h_flex()
        .id("nav-bar")
        .flex_none()
        .h(scaled_px(style::NAV_HEIGHT))
        .items_center()
        .gap(scaled_px(style::GRID_GAP))
        .pl(scaled_px(style::GRID_INSET))
        .pr(scaled_px(style::MARGIN))
        .mb(scaled_px(style::MARGIN))
        .bg(appearance.toolbar_bg())
        .text_color(appearance.toolbar_fg())
}

fn nav_button_widths(panel_buttons: usize) -> (f32, f32) {
    const CONTROLS: f32 = 3.0;
    let panels = panel_buttons as f32;
    // The stretch and separator use two extra flex slots in the nav bar.
    let gaps = (panels + CONTROLS + 1.0) * style::GRID_GAP;
    let spacing = style::GRID_INSET + style::MARGIN + style::NAV_CONTROL_SPACER + gaps;
    let available = style::SIDEBAR_WIDTH - spacing;
    // Keep panel spacing close to Sidebery when the added bookmark button crowds it.
    let min_control_width = style::NAV_ICON + style::MARGIN;
    let panel_space = available - CONTROLS * min_control_width;
    let panel_width = style::NAV_BUTTON.min((panel_space / panels).floor());
    let control_space = available - panels * panel_width;
    let control_width = style::NAV_BUTTON.min((control_space / CONTROLS).floor());
    (panel_width, control_width)
}

fn nav_button(
    appearance: &SidebarAppearance,
    id: impl Into<ElementId>,
    data: &'static [u8],
    color: Rgba,
    active: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .relative()
        .size(scaled_px(style::NAV_BUTTON))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(scaled_px(appearance.radius))
        .when(active, |this| {
            let fill = if appearance.dark {
                style::nav_active_bg()
            } else {
                appearance.active_bg()
            };
            this.bg(fill).shadow(vec![
                BoxShadow::new(px(0.), px(0.), rgba(0xffffff12).into())
                    .spread_radius(scaled_px(1.))
                    .inset(),
                BoxShadow::new(px(0.), scaled_px(1.), rgba(0x00000036).into())
                    .blur_radius(scaled_px(3.)),
            ])
        })
        .when(!active, |this| this.hover(|s| s.bg(style::hover_overlay())))
        .active(|s| s.bg(style::pressed_overlay()))
        .child(icon_svg(data, style::NAV_ICON, color))
}

/// Sidebery's dark active-element shadow, shared by rows and pinned tabs.
fn active_tab_shadow() -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(px(0.), scaled_px(1.), rgba(0x00000048).into())
            .blur_radius(scaled_px(4.))
            .spread_radius(scaled_px(-1.)),
        BoxShadow::new(px(0.), px(0.), rgba(0xffffff08).into())
            .spread_radius(scaled_px(1.))
            .inset(),
    ]
}

fn new_tab_button(id: &'static str, data: &'static [u8], color: Rgba) -> Stateful<Div> {
    div()
        .id(id)
        .h(scaled_px(style::NEW_TAB_BUTTON))
        .flex()
        .items_center()
        .justify_center()
        .rounded(scaled_px(style::RADIUS))
        .hover(|s| s.bg(style::hover_overlay()))
        .active(|s| s.bg(style::pressed_overlay()))
        .child(icon_svg(data, 16., color))
}

/// The page's favicon (or a globe), with the loading spinner over its
/// lower right corner. Folded parents dim it under the fold arrow.
fn favicon_box(
    appearance: &SidebarAppearance,
    tab: Option<&TabState>,
    active: bool,
    folded: bool,
    size: f32,
) -> Div {
    let unloaded = tab.is_some_and(|tab| tab.view == super::ViewLifecycle::Unloaded);
    let loading = !unloaded && tab.is_some_and(|t| t.loading);
    let fg = appearance.tab_fg(active);
    let icon = tab_favicon_image(tab, size, fg);
    div()
        .relative()
        .size(scaled_px(size))
        .when(unloaded, |icon| {
            icon.opacity(style::UNLOADED_FAVICON_OPACITY)
        })
        .child(
            div()
                .size_full()
                .when(folded, |this| this.opacity(0.2))
                .group_hover("favicon", |s| s.opacity(0.2))
                .child(icon),
        )
        .when(loading, |this| {
            this.child(spinner(fg, appearance.animation))
        })
}

fn tab_favicon_image(tab: Option<&TabState>, size: f32, fg: Rgba) -> AnyElement {
    if let Some(image) = tab.and_then(|tab| tab.favicon.clone()) {
        return img(image).size(scaled_px(size)).into_any_element();
    }
    let globe = move || {
        icon_svg(icon::WEB, size, fg)
            .opacity(0.8)
            .into_any_element()
    };
    if let Some(path) = tab.and_then(|tab| tab.cached_favicon.clone()) {
        return img(path)
            .size(scaled_px(size))
            .with_fallback(globe)
            .into_any_element();
    }
    globe()
}

/// Sidebery's progress spinner: a 12 px ring turning twice a second.
fn spinner(fg: Rgba, animation: Option<Duration>) -> Div {
    let place = |svg: Svg| svg.absolute().top_0().left_0();
    div()
        .absolute()
        .right(scaled_px(-4.))
        .bottom(scaled_px(-4.))
        .size(scaled_px(12.))
        .child(place(icon_svg(
            icon::SPINNER_TRACK,
            12.,
            style::progress_track(),
        )))
        .child(
            place(icon_svg(icon::SPINNER_ARC, 12., fg)).when_some(animation, |arc, duration| {
                arc.with_timed_transformation(TimedTransformation::rotation(
                    duration.mul_f32(500. / 160.),
                    Transformation::default(),
                ))
            }),
        )
}

/// The fold arrow: shown while hovering a parent's favicon, pointing right
/// while the branch is folded.
fn fold_icon(folded: bool, color: Rgba) -> Svg {
    let arrow = icon_svg(icon::EXPAND, style::FAVICON, color)
        .absolute()
        .top_0()
        .left_0();
    if folded {
        arrow.with_transformation(Transformation::rotate(radians(
            -std::f32::consts::FRAC_PI_2,
        )))
    } else {
        arrow.invisible().group_hover("favicon", |s| s.visible())
    }
}

fn pinned_favicon(appearance: &SidebarAppearance, tab: Option<&TabState>, active: bool) -> Div {
    let offset = scaled_px((style::PINNED_SIZE - style::PINNED_FAVICON) / 2.0);
    div().absolute().top(offset).left(offset).child(favicon_box(
        appearance,
        tab,
        active,
        false,
        style::PINNED_FAVICON,
    ))
}

fn pinned_audio_badge(appearance: &SidebarAppearance, tab: &TabState) -> Div {
    div()
        .absolute()
        .top_0()
        .right_0()
        .size(scaled_px(16.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(scaled_px(style::RADIUS - 1.0))
        .bg(appearance.frame_bg())
        .border_1()
        .border_color(rgb(0x7a7a7a))
        .child(icon_svg(
            if tab.muted { icon::MUTE } else { icon::LOUD },
            12.,
            appearance.frame_fg(),
        ))
}

/// One of Sidebery's tree lines: a 1 px line left of the row per level.
fn level_line(appearance: &SidebarAppearance, level: usize, depth: usize) -> Div {
    let x = (level - depth) as f32 * style::INDENT - style::INDENT / 2.0;
    div()
        .absolute()
        .left(scaled_px(x))
        .top(scaled_px(-(4.0 + appearance.margin)))
        .w(scaled_px(1.))
        .h(scaled_px(appearance.row_height() + appearance.margin))
        .bg(appearance.indent_line())
}

/// The accent line where a dragged tab would be inserted at `level`.
fn drop_line(level: usize, top: Pixels) -> Div {
    div()
        .absolute()
        .left(scaled_px(level as f32 * style::INDENT))
        .right_0()
        .top(top)
        .h(scaled_px(style::MARGIN))
        .rounded(scaled_px(1.))
        .bg(style::accent())
}
