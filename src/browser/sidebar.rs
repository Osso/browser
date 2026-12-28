//! The Sidebery-style sidebar: panel nav bar, pinned tabs, the active
//! panel's tab tree, the new-tab bar, and tab drag and drop.

use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::h_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_widgets::Metal as _;

use super::appearance::SidebarAppearance;
use super::mouse::{self, WheelZone};
#[cfg(feature = "panels")]
use super::panel_nav::NavMode;
use super::sidebar_search::{Destination, ResultKey, result_style};
use super::style::{self, SiteIcon, icon, scaled_px, site_icon};
use super::tab_adornments::{badge_mark, color_layer, unread_mark, urgent_dot};
use super::tab_drag::HoverTarget;
use super::{Browser, TabState};
use crate::browser::controls::{accessible_control, sidebar_palette};
use crate::engine::TabId;
use crate::tabs::{PanelId, PinSlot, Row, Zone};

/// The value carried while a tab is dragged.
#[derive(Clone, Debug)]
pub struct DraggedTab(pub TabId, Arc<[TabId]>);

impl DraggedTab {
    pub(super) fn roots(&self) -> &[TabId] {
        &self.1
    }
}

#[cfg(any(feature = "panels", feature = "history", feature = "bookmarks"))]
#[derive(Clone)]
pub(super) enum SidebarTransfer {
    #[cfg(feature = "panels")]
    Closed(TabId),
    #[cfg(feature = "history")]
    History(Vec<String>),
    #[cfg(feature = "bookmarks")]
    Bookmarks(Vec<crate::bookmarks::BookmarkId>),
}

/// Where a dragged tab would land, shown as a marker.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DropMarker {
    /// Relative to a visible row of the active panel.
    Row {
        target: TabId,
        zone: Zone,
        level_offset: i32,
    },
    /// Below the last row.
    End { level_offset: i32 },
    /// Into the pinned tabs.
    Pinned(PinSlot),
}

/// Draws the dragged tab's title next to the pointer.
#[cfg(any(feature = "panels", feature = "history"))]
pub struct DragPreview {
    pub(super) title: SharedString,
}

#[cfg(any(feature = "panels", feature = "history"))]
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
pub(super) fn zone_at(bounds: Bounds<Pixels>, y: Pixels) -> Zone {
    let fraction = (y - bounds.origin.y) / bounds.size.height;
    if fraction < 0.25 {
        Zone::Before
    } else if fraction < 0.75 {
        Zone::Inside
    } else {
        Zone::After
    }
}

fn pin_slot_marker(
    marker: Option<DropMarker>,
    id: TabId,
    column: bool,
    accent: Rgba,
) -> Option<Div> {
    let edge = match marker {
        Some(DropMarker::Pinned(PinSlot::Before(tab))) if tab == id => false,
        Some(DropMarker::Pinned(PinSlot::After(tab))) if tab == id => true,
        _ => return None,
    };
    let mark = div().absolute().bg(accent);
    if column {
        return Some(
            mark.left_0()
                .right_0()
                .h(scaled_px(2.))
                .when(edge, |mark| mark.bottom_0())
                .when(!edge, |mark| mark.top_0()),
        );
    }
    Some(
        mark.top_0()
            .bottom_0()
            .w(scaled_px(2.))
            .when(edge, |mark| mark.right_0())
            .when(!edge, |mark| mark.left_0()),
    )
}

fn selection_outline(active: bool, accent: Rgba) -> Div {
    div()
        .absolute()
        .inset_0()
        .rounded(scaled_px(style::RADIUS))
        .bg(style::active_bg())
        .border(scaled_px(if active { 2. } else { 1. }))
        .border_color(accent)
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
pub(super) fn icon_svg(data: &'static [u8], size: f32, color: impl Into<Hsla>) -> Svg {
    svg()
        .data(data)
        .size(scaled_px(size))
        .flex_none()
        .text_color(color)
}

mod drag_preview;
mod new_tab;
mod pinned;
mod row_motion;
mod tab_rows;
pub(super) use row_motion::RowMotion;
pub(super) use tab_rows::{TAB_LIST_OVERDRAW, reveal_tab_list_item};

impl Browser {
    #[cfg(feature = "panels")]
    pub(super) fn panel_picker_open(&self) -> bool {
        self.hidden_panels_open
    }

    pub(super) fn render_sidebar(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let is_dark = self.sidebar_appearance.dark;
        let sidebar = style::in_scheme(is_dark, || self.render_tab_bar(window, cx));
        #[cfg(feature = "panels")]
        let sidebar = sidebar.children(self.render_panel_popup(cx));
        sidebar
    }

    fn render_tab_bar(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let appearance = &self.sidebar_appearance;
        let contents = self.render_sidebar_contents(window, cx);
        #[cfg(feature = "panels")]
        let body = match self.nav_mode() {
            NavMode::Left => h_flex()
                .h_full()
                .child(self.render_sidebar_nav(window, cx))
                .child(contents),
            NavMode::Right => h_flex()
                .h_full()
                .child(contents)
                .child(self.render_sidebar_nav(window, cx)),
            _ => h_flex().h_full().child(contents),
        };
        #[cfg(not(feature = "panels"))]
        let body = h_flex().h_full().child(contents);
        let sidebar = v_flex_full().w(scaled_px(style::SIDEBAR_WIDTH));
        #[cfg(feature = "panels")]
        let sidebar = sidebar.when(!self.nav_mode().is_horizontal(), |sidebar| {
            sidebar.pt(scaled_px(style::SIDEBAR_TOP))
        });
        let sidebar = sidebar
            .flex_none()
            .relative()
            .bg(appearance.frame_bg())
            .text_color(appearance.frame_fg())
            .text_size(appearance.tab_font())
            .id("sidebar")
            .on_hover(cx.listener(|this, hovered: &bool, window, cx| {
                this.sidebar_pointer_inside = *hovered;
                #[cfg(feature = "panels")]
                this.schedule_temporary_panel_close(*hovered, window, cx);
                if !hovered {
                    this.apply_preselection(window, cx);
                    this.finish_deferred_tab_visibility(cx);
                }
            }))
            .when_some(appearance.font.clone(), |this, font| this.font_family(font))
            .child(body)
            .children(self.render_sidebar_notices(cx))
            .children(self.render_selection_count(cx));
        #[cfg(feature = "panels")]
        let sidebar = sidebar.children(self.render_recent_nav_popup(cx));
        sidebar
    }

    fn render_sidebar_contents(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let inline = self.inline_hover_id(window.viewport_size());
        let body = v_flex_full().relative().flex_1().min_w_0();
        #[cfg(feature = "panels")]
        let body = body.when(self.nav_mode().is_horizontal(), |sidebar| {
            sidebar.child(self.render_sidebar_nav(window, cx))
        });
        let body = body
            .when(
                !matches!(self.sidebar_destination(), Destination::Tabs(_)),
                |sidebar| {
                    sidebar.on_scroll(cx.listener(|this, event, window, cx| {
                        this.sidebar_scroll(WheelZone::OtherPanel, event, window, cx);
                    }))
                },
            )
            .children(self.render_tab_close_warning(cx))
            .when(self.sidebar_search_visible(), |this| {
                this.child(self.render_sidebar_search(cx))
            })
            .map(|this| match self.sidebar_destination() {
                Destination::Tabs(panel) => this.child(self.render_tab_sidebar(panel, inline, cx)),
                #[cfg(feature = "history")]
                #[cfg(feature = "panels")]
                Destination::History if self.nav_popups.history_open => this
                    .child(self.render_tab_sidebar(self.active_panel, inline, cx))
                    .child(deferred(self.render_history_subpanel(cx))),
                #[cfg(feature = "history")]
                Destination::History => this.child(self.history_panel.clone()),
                #[cfg(not(feature = "history"))]
                Destination::History => {
                    this.child(self.render_tab_sidebar(self.active_panel, inline, cx))
                }
                #[cfg(feature = "bookmarks")]
                Destination::Bookmarks => this.child(self.render_bookmarks_panel(cx)),
            });
        #[cfg(feature = "panels")]
        let body = body.children(self.render_bottom_subpanel_bar(cx));
        body
    }

    #[cfg(feature = "panels")]
    pub(super) fn update_nav_drag_hover(
        &mut self,
        event: &DragMoveEvent<DraggedTab>,
        target: HoverTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.bounds.contains(&event.event.position) {
            self.set_drop_marker(None, cx);
            self.update_drag_hover(target, event.bounds, window, cx);
        }
    }

    fn render_pinned_bar(
        &self,
        pinned: Vec<TabId>,
        layout: pinned::PinLayout,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let dragging = cx.has_active_drag() && !self.sidebar_transfer_drag;
        let marked = self.drop_marker == Some(DropMarker::Pinned(PinSlot::End));
        h_flex()
            .id("pinned-bar")
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                this.sidebar_scroll(WheelZone::Pinned, event, window, cx);
            }))
            .flex_none()
            .when(!layout.is_side(), |bar| bar.flex_wrap())
            .gap(scaled_px(style::GRID_GAP))
            .px(scaled_px(style::GRID_INSET))
            .when(
                layout.is_side() && (!pinned.is_empty() || dragging),
                |bar| {
                    bar.flex_col()
                        .max_h_full()
                        .overflow_y_scroll()
                        .w(scaled_px(style::PINNED_SIZE + style::GRID_INSET * 2.))
                },
            )
            .when(!pinned.is_empty() || dragging, |this| {
                this.pb(scaled_px(style::GRID_GAP))
            })
            .children(
                pinned
                    .into_iter()
                    .map(|id| self.render_pinned_tab(id, layout, cx)),
            )
            .when(dragging, |this| {
                this.child(
                    div()
                        .size(scaled_px(style::PINNED_SIZE))
                        .rounded(scaled_px(style::RADIUS))
                        .border_1()
                        .border_dashed()
                        .border_color(if marked {
                            self.sidebar_appearance.accent_mark()
                        } else {
                            style::indent_line()
                        }),
                )
            })
            .on_drag_move(
                cx.listener(|this, event: &DragMoveEvent<DraggedTab>, _, cx| {
                    if event.bounds.contains(&event.event.position) {
                        this.set_drop_marker(Some(DropMarker::Pinned(PinSlot::End)), cx);
                    }
                }),
            )
            .on_drop(cx.listener(|this, dragged: &DraggedTab, window, cx| {
                this.drop_tab(dragged, window, cx)
            }))
    }

    fn render_pinned_tab(
        &self,
        id: TabId,
        layout: pinned::PinLayout,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = id == self.active;
        let panel = self.tree.panel(id).unwrap_or(0);
        let tab = self.tabs.get(&id);
        let appearance = &self.sidebar_appearance;
        self.tab_plate(id, tab, active, cx)
            .id(("pinned", id as usize))
            .size(scaled_px(style::PINNED_SIZE))
            .when(layout.list, |row| row.w_full())
            .flex_none()
            .when(self.mouse.preselected == Some(id), |this| {
                this.border_1().border_color(appearance.accent_mark())
            })
            .child(pinned_favicon(appearance, tab, active))
            .when_some(tab.filter(|_| layout.list), |row, tab| {
                row.child(pinned::pin_title(tab, self.render_title_edit(id)))
            })
            .child(pinned_stripe(self.tab_container_color(tab).unwrap_or_else(
                || {
                    self.sidebar_appearance
                        .marker_color(self.panel(panel).color)
                },
            )))
            .when_some(tab.and_then(|tab| tab.color), |tile, color| {
                tile.child(tab_color_mark(color))
            })
            .when_some(
                tab.filter(|t| t.playing || t.muted || t.media_paused),
                |this, tab| {
                    let badge =
                        pinned_audio_badge(appearance, tab).id(("pinned-audio", id as usize));
                    this.child(Self::bind_tab_audio_button(badge, id, tab, cx))
                },
            )
            .when(self.selection.contains(id), |tile| {
                tile.child(selection_outline(active, appearance.accent_mark()))
            })
            .children(self.render_tab_adornments(id, tab, true))
            .children(pin_slot_marker(
                self.drop_marker,
                id,
                layout.vertical_slots(),
                appearance.accent_mark(),
            ))
            .map(|this| self.register_tab_interactions(this, id, cx))
            .on_drag_move(cx.listener(
                move |this, event: &DragMoveEvent<DraggedTab>, window, cx| {
                    this.update_pinned_drag_hover(id, layout.vertical_slots(), event, window, cx);
                },
            ))
    }

    fn update_pinned_drag_hover(
        &mut self,
        id: TabId,
        column: bool,
        event: &DragMoveEvent<DraggedTab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let position = event.event.position;
        if !event.bounds.contains(&position) {
            return;
        }
        let before = if column {
            position.y < event.bounds.origin.y + event.bounds.size.height / 2.
        } else {
            position.x < event.bounds.origin.x + event.bounds.size.width / 2.
        };
        let slot = if before {
            PinSlot::Before(id)
        } else {
            PinSlot::After(id)
        };
        self.set_drop_marker(Some(DropMarker::Pinned(slot)), cx);
        if event.drag(cx).0 != id {
            self.update_drag_hover(
                HoverTarget::Tab { id, pointer: false },
                event.bounds,
                window,
                cx,
            );
        }
    }

    pub(super) fn tab_container_color(&self, tab: Option<&TabState>) -> Option<Rgba> {
        #[cfg(not(feature = "containers"))]
        {
            let _ = tab;
            None
        }
        #[cfg(feature = "containers")]
        {
            let id = tab?.container.as_ref()?;
            let container = self.containers.find(id)?;
            Some(self.sidebar_appearance.marker_color(container.color))
        }
    }

    /// The title that names the tab, and its own buttons, for accessibility.
    fn tab_title(&self, id: TabId) -> SharedString {
        self.tabs
            .get(&id)
            .map_or_else(SharedString::default, TabState::accessible_name)
    }

    fn register_tab_interactions(
        &self,
        tab: Stateful<Div>,
        id: TabId,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let accessible_tab = accessible_control(
            ("accessible-tab", id as usize),
            Role::Tab,
            self.tab_title(id),
            cx.listener(move |this, _, window, cx| this.activate_clicked_tab(id, window, cx)),
        )
        .aria_selected(id == self.active)
        .top_0()
        .left_0()
        .size_full();
        tab.child(accessible_tab)
            .on_mouse_down(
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
                tab.on_drag(
                    self.tab_drag_payload(id),
                    drag_preview::render_drag_preview(cx),
                )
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
            if !self.tab_selection_reset_locked() {
                self.selection.clear();
            }
            if !self.tree.is_pinned(id) {
                self.finish_tab_search_switch(id, window, cx);
            }
            self.select_tab(id, window, cx);
        }
        cx.notify();
    }

    fn render_tab_row(
        &self,
        rows: &[Row],
        row: Row,
        swept: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let id = row.id;
        let active = id == self.active;
        let tab = self.tabs.get(&id);
        let marker = self.row_marker(id);
        let marker_level = marker.and_then(|_| self.marker_level(rows));
        let appearance = &self.sidebar_appearance;
        let row = div()
            .id(("tab", id as usize))
            .group("tab-row")
            .relative()
            .flex_none()
            .min_h(scaled_px(appearance.first_line_height()))
            .pl(scaled_px(row.level as f32 * style::INDENT))
            .when(self.prefs.borrow().bool("tabs.level_dots"), |row_el| {
                row_el
                    .children((0..row.level).map(|depth| level_line(appearance, row.level, depth)))
            })
            .child(self.render_tab_body(row, active, tab, marker == Some(Zone::Inside), cx))
            .when(swept || self.mouse.preselected == Some(id), |this| {
                this.border_1().border_color(appearance.accent_mark())
            })
            .when_some(marker.zip(marker_level), |this, (zone, level)| match zone {
                Zone::Before => this.child(drop_line(
                    level,
                    scaled_px(-appearance.margin),
                    appearance.accent_mark(),
                )),
                Zone::After => {
                    this.child(drop_line(level, px(0.), appearance.accent_mark()).top_full())
                }
                Zone::Inside => this,
            })
            .map(|this| self.register_tab_interactions(this, id, cx))
            .on_drag_move(cx.listener(
                move |this, event: &DragMoveEvent<DraggedTab>, window, cx| {
                    this.update_row_drag_marker(id, event, window, cx);
                },
            ))
            .on_drop(cx.listener(|this, dragged: &DraggedTab, window, cx| {
                this.drop_tab(dragged, window, cx)
            }));
        #[cfg(any(feature = "panels", feature = "history", feature = "bookmarks"))]
        let row = self.register_row_transfer(row, id, cx);
        row
    }

    fn update_row_drag_marker(
        &mut self,
        id: TabId,
        event: &DragMoveEvent<DraggedTab>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let position = event.event.position;
        let over_row = event.bounds.contains(&position)
            && self.commands.scroll.viewport_bounds().contains(&position);
        if !over_row || self.panel_picker_open() {
            return;
        }
        let zone = zone_at(event.bounds, position.y);
        let level_offset = self.level_offset(position.x);
        self.set_drop_marker(
            Some(DropMarker::Row {
                target: id,
                zone,
                level_offset,
            }),
            cx,
        );
        let dragged = event.drag(cx).0;
        let own_branch = id == dragged || self.tree.ancestors(id).any(|parent| parent == dragged);
        if zone != Zone::Inside || own_branch {
            self.clear_drag_hover();
            return;
        }
        let pointer = position.x < scaled_px(style::DRAG_POINTER_WIDTH);
        self.update_drag_hover(HoverTarget::Tab { id, pointer }, event.bounds, window, cx);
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
        let audible = tab.is_some_and(|t| t.playing || t.muted || t.media_paused);
        let body = self
            .tab_plate(id, tab, active, cx)
            .id(("tab-result", id as usize))
            .w_full()
            .min_h(scaled_px(self.sidebar_appearance.first_line_height()))
            .when(self.selection.contains(id), |body| {
                body.child(selection_outline(
                    active,
                    self.sidebar_appearance.accent_mark(),
                ))
            })
            .when(drop_inside, |this| {
                this.border_1()
                    .border_color(self.sidebar_appearance.accent_mark())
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
            .children(self.render_accessible_close(id, cx))
            .children(self.tab_indicator(tab, row.panel));
        self.style_tab_search_result(id, body)
    }

    fn style_tab_search_result(&self, id: TabId, body: Stateful<Div>) -> Stateful<Div> {
        let needle = self.sidebar_search.needle();
        let matched = needle.is_some_and(|needle| self.tab_matches_search(id, needle));
        let selected = self.sidebar_search.selected(&ResultKey::Tab(id));
        result_style(body, matched, selected, self.sidebar_appearance.dark)
    }

    fn tab_plate(&self, id: TabId, tab: Option<&TabState>, active: bool, cx: &App) -> Div {
        let appearance = &self.sidebar_appearance;
        div()
            .relative()
            .rounded(scaled_px(appearance.radius))
            .when(appearance.plain && !active, |plate| {
                plate.bg(appearance.toolbar_bg())
            })
            .when(active, |plate| {
                plate
                    .text_color(appearance.tab_fg(true))
                    .child(active_tab_metal(appearance, cx))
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
        let pending = tab.is_some_and(|tab| !tab.loading) && self.tab_reload.is_pending(id);
        let pending = pending.then(|| pending_mark(&self.sidebar_appearance, pinned));
        let osso = tab.is_some_and(TabState::is_osso);
        let osso = osso.then(|| osso_mark(&self.sidebar_appearance, pinned));
        unread.into_iter().chain(badge).chain(pending).chain(osso)
    }

    fn tab_indicator(&self, tab: Option<&TabState>, panel: PanelId) -> Option<Div> {
        const CONTAINER_WIDTH: f32 = 3.;
        const PANEL_WIDTH: f32 = 2.;
        if let Some(color) = self.tab_container_color(tab) {
            return Some(tab_stripe(color, CONTAINER_WIDTH));
        }
        (panel != 0).then(|| {
            tab_stripe(
                self.sidebar_appearance
                    .marker_color(self.panel(panel).color),
                PANEL_WIDTH,
            )
        })
    }

    fn render_tab_title(&self, id: TabId, tab: Option<&TabState>, audible: bool) -> Div {
        let title_indent = if audible {
            style::FAVICON - 1.0 + style::AUDIO_BUTTON
        } else {
            style::FAVICON - 1.0 + style::FAV_MARGIN + style::TAB_PADDING
        };
        let appearance = &self.sidebar_appearance;
        let top = style::TAB_PADDING + style::TITLE_PADDING + appearance.height_delta / 2.0;
        let left = style::TAB_PADDING + style::FAV_MARGIN + title_indent;
        let bottom = (appearance.first_line_height() - top - style::TITLE_LINE).max(0.);
        let title =
            appearance
                .title_style(div().min_w_0())
                .map(|title| match self.render_title_edit(id) {
                    Some(input) => title.child(input),
                    None => title
                        .when(self.is_unloaded(id), |title| {
                            title.opacity(style::UNLOADED_TITLE_OPACITY)
                        })
                        .child(appearance.title_text(
                            tab.map_or_else(SharedString::default, |tab| {
                                tab.display_title().clone()
                            }),
                        )),
                });
        appearance
            .reserve_close_title_padding(div().pr(scaled_px(style::TAB_PADDING * 2.)))
            .pt(scaled_px(top))
            .pl(scaled_px(left))
            .pb(scaled_px(bottom))
            .child(title)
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
                let action = if row.folded { "Unfold" } else { "Fold" };
                this.child(fold_icon(row.folded, appearance.tab_fg(active)))
                    .role(Role::Button)
                    .aria_label(format!("{action} {}", self.tab_title(id)))
                    .aria_expanded(!row.folded)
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
        let button = div()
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
                tab_audio_icon(tab),
                style::AUDIO_ICON_SIZE,
                self.sidebar_appearance.tab_fg(id == self.active),
            ));
        Self::bind_tab_audio_button(button, id, tab, cx)
    }

    fn render_close_button(&self, id: TabId, cx: &mut Context<Self>) -> impl IntoElement {
        let appearance = &self.sidebar_appearance;
        let size = appearance.first_line_height() - style::CLOSE_MARGIN * 2.0;
        let button = div()
            .id(("close", id as usize))
            .absolute()
            .top(scaled_px(style::CLOSE_MARGIN))
            .right(scaled_px(style::CLOSE_MARGIN))
            .size(scaled_px(size))
            .flex()
            .items_center()
            .justify_center()
            .rounded(scaled_px(style::RADIUS - style::CLOSE_MARGIN))
            .hover(|s| s.bg(style::hover_overlay()))
            .child(
                icon_svg(
                    icon::CLOSE,
                    18.,
                    self.sidebar_appearance.tab_fg(id == self.active),
                )
                .opacity(0.7),
            )
            .map(|button| appearance.close_button(button));
        mouse::register_close_button(button, id, cx)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    if !this.prefs.borrow().bool("mouse.tabCloseOnMouseUp") {
                        this.close_branches(&[id], window, cx);
                    }
                }),
            )
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    if this.prefs.borrow().bool("mouse.tabCloseOnMouseUp") {
                        this.close_branches(&[id], window, cx);
                    }
                }),
            )
    }

    /// The Close button for accessibility clients, which can press it while it is not shown.
    fn render_accessible_close(&self, id: TabId, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let appearance = &self.sidebar_appearance;
        if !appearance.has_close_button() {
            return None;
        }
        let size = appearance.first_line_height() - style::CLOSE_MARGIN * 2.0;
        let button = accessible_control(
            ("accessible-close", id as usize),
            Role::Button,
            format!("Close {}", self.tab_title(id)),
            cx.listener(move |this, _, window, cx| this.close_tab_from_pointer(id, window, cx)),
        );
        Some(
            button
                .top(scaled_px(style::CLOSE_MARGIN))
                .right(scaled_px(style::CLOSE_MARGIN))
                .size(scaled_px(size)),
        )
    }

    fn tab_drag_payload(&self, id: TabId) -> DraggedTab {
        let selection = self.selection.menu_targets(&self.tree, id);
        let roots = self.tree.branch_roots(&selection);
        DraggedTab(id, roots.into())
    }

    /// Whole tree levels the pointer moved left of where the drag started.
    pub(super) fn level_offset(&self, x: Pixels) -> i32 {
        ((x - self.press_x) / scaled_px(style::DROP_LEVEL_STEP)) as i32
    }

    /// The marker's zone if it points at this tab.
    fn row_marker(&self, id: TabId) -> Option<Zone> {
        match self.drop_marker {
            Some(DropMarker::Row { target, zone, .. }) if target == id => Some(zone),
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

fn pending_mark(appearance: &SidebarAppearance, pinned: bool) -> Div {
    favicon_corner_mark(6., appearance, pinned).bg(appearance.frame_fg())
}

/// Shows that the experimental Osso engine draws the page.
fn osso_mark(appearance: &SidebarAppearance, pinned: bool) -> Div {
    const SIZE: f32 = 10.;
    favicon_corner_mark(SIZE, appearance, pinned)
        .bg(gpui_kit::rgb(0xc2410c))
        .text_color(gpui_kit::rgb(0xffffff))
        .text_size(scaled_px(8.))
        .line_height(scaled_px(SIZE))
        .text_center()
        .child("O")
}

/// A round mark on the lower right corner of the favicon.
fn favicon_corner_mark(size: f32, appearance: &SidebarAppearance, pinned: bool) -> Div {
    let offset = if pinned {
        (style::PINNED_SIZE + style::PINNED_FAVICON) / 2. - size + 1.
    } else {
        style::TAB_PADDING + style::FAV_MARGIN + style::FAVICON - size + 1.
    };
    let top = offset
        + if pinned {
            0.
        } else {
            appearance.height_delta / 2.
        };
    div()
        .absolute()
        .left(scaled_px(offset))
        .top(scaled_px(top))
        .size(scaled_px(size))
        .rounded_full()
}

fn tab_audio_icon(tab: &TabState) -> &'static [u8] {
    if tab.media_paused {
        return icon::AUDIO_PAUSED;
    }
    if tab.muted { icon::MUTE } else { icon::LOUD }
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

#[cfg(feature = "panels")]
pub(super) fn nav_bar_frame(appearance: &SidebarAppearance) -> Stateful<Div> {
    h_flex()
        .id("nav-bar")
        .relative()
        .flex_none()
        .items_center()
        .gap(scaled_px(style::GRID_GAP))
        .pl(scaled_px(style::GRID_INSET))
        .pr(scaled_px(style::MARGIN))
        .mb(scaled_px(style::MARGIN))
        .bg(appearance.toolbar_bg())
        .text_color(appearance.toolbar_fg())
}

#[cfg(feature = "panels")]
pub(super) fn nav_button(
    appearance: &SidebarAppearance,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    data: &'static [u8],
    color: Rgba,
    active: bool,
) -> Stateful<Div> {
    nav_button_content(
        appearance,
        id,
        label,
        icon_svg(data, style::NAV_ICON, color).into_any_element(),
        active,
    )
}

#[cfg(feature = "panels")]
pub(super) fn nav_button_content(
    appearance: &SidebarAppearance,
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    glyph: AnyElement,
    active: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .aria_selected(active)
        .relative()
        .size(scaled_px(style::NAV_BUTTON))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(scaled_px(appearance.radius))
        .when(active, |this| {
            this.bg(appearance.nav_active_bg()).shadow(vec![
                BoxShadow::new(px(0.), px(0.), rgba(0xffffff12).into())
                    .spread_radius(scaled_px(1.))
                    .inset(),
                BoxShadow::new(px(0.), scaled_px(1.), rgba(0x00000036).into())
                    .blur_radius(scaled_px(3.)),
            ])
        })
        .when(!active, |this| this.hover(|s| s.bg(style::hover_overlay())))
        .active(|s| s.bg(style::pressed_overlay()))
        .child(glyph)
}

/// Fills the active tab's plate. Its border must not take layout space from the row.
fn active_tab_metal(appearance: &SidebarAppearance, cx: &App) -> Div {
    let palette = sidebar_palette(appearance, appearance.toolbar_bg(), cx);
    div()
        .absolute()
        .inset_0()
        .rounded(scaled_px(appearance.radius))
        .selected_bar(&palette)
        // A color the user gave the active tab replaces the metal.
        .when_some(appearance.custom_active_bg(), |metal, fill| metal.bg(fill))
}

fn new_tab_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    graphic: impl IntoElement,
) -> Stateful<Div> {
    div()
        .id(id)
        .role(Role::Button)
        .aria_label(label)
        .h(scaled_px(style::NEW_TAB_BUTTON))
        .flex()
        .items_center()
        .justify_center()
        .rounded(scaled_px(style::RADIUS))
        .hover(|s| s.bg(style::hover_overlay()))
        .active(|s| s.bg(style::pressed_overlay()))
        .child(graphic)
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
    let icon = tab_favicon_image(tab, size, fg, appearance.frame_bg());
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

/// The icon does not change when its row is selected, so `background` is that of the tab bar.
fn tab_favicon_image(tab: Option<&TabState>, size: f32, fg: Rgba, background: Rgba) -> AnyElement {
    if let Some(image) = tab.and_then(|tab| tab.favicon.clone()) {
        return site_icon(SiteIcon::Image(image), scaled_px(size), background).into_any_element();
    }
    let globe = move || {
        icon_svg(icon::WEB, size, fg)
            .opacity(0.8)
            .into_any_element()
    };
    if let Some(path) = tab.and_then(|tab| tab.cached_favicon.clone()) {
        return site_icon(SiteIcon::File(path.into()), scaled_px(size), background)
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
        .border_color(style::badge_border())
        .child(icon_svg(
            tab_audio_icon(tab),
            style::AUDIO_ICON_SIZE,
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
        .bottom(scaled_px(4.))
        .w(scaled_px(1.))
        .bg(appearance.indent_line())
}

/// The accent line where a dragged tab would be inserted at `level`.
fn drop_line(level: usize, top: Pixels, accent: Rgba) -> Div {
    div()
        .absolute()
        .left(scaled_px(level as f32 * style::INDENT))
        .right_0()
        .top(top)
        .h(scaled_px(style::MARGIN))
        .rounded(scaled_px(1.))
        .bg(accent)
}

#[cfg(test)]
mod tests {
    use super::{Zone, zone_at};
    use gpui_kit::{bounds, point, px, size};

    #[test]
    fn row_drop_zones_split_at_a_quarter_and_three_quarters() {
        let row = bounds(point(px(0.), px(100.)), size(px(200.), px(40.)));
        let zone = |y: f32| zone_at(row, px(y));
        assert!(matches!(zone(109.9), Zone::Before));
        assert!(matches!(zone(110.), Zone::Inside));
        assert!(matches!(zone(129.9), Zone::Inside));
        assert!(matches!(zone(130.), Zone::After));
    }
}
