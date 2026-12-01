//! Sidebar nav layout, panel drag reordering, and optional launcher buttons.

mod audio;
mod keyboard;
mod order;
mod popups;
mod subpanels;

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::appearance::SidebarAppearance;
use super::commands::PanelShortcutTarget;
use super::mouse::WheelZone;
use super::sidebar::{DraggedTab, icon_svg, nav_bar_frame, nav_button, nav_button_content};
use super::sidebar_search::Destination;
use super::style::{self, icon, scaled_px};
use super::tab_adornments::urgent_dot;
use super::tab_menu::Target;
use super::{Browser, ToggleSearch};
use crate::panel_layout::{
    AuxiliaryPanelKind, CustomPanelIcon, NavControl, NavItem, Panel, nav_items,
};
use crate::tabs::PanelId;

const BOOKMARKS: &[u8] = super::bookmarks_panel::BOOKMARKS_NAV;
const RECENT: &[u8] = include_bytes!("../../assets/icons/clock-arrow.svg");
const ADD_PANEL: &[u8] = include_bytes!("../../assets/icons/add-tabs-panel.svg");
const REMUTE: &[u8] = include_bytes!("../../assets/icons/loud.svg");
const MUTED: &[u8] = include_bytes!("../../assets/icons/mute.svg");
const COLLAPSE: &[u8] = include_bytes!("../../assets/icons/collapse-all.svg");
const EXPAND: &[u8] = include_bytes!("../../assets/icons/expand-all.svg");

pub(super) use popups::NavPopups;

struct DraggedPanel(PanelId);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Entry {
    Panel(PanelId),
    Auxiliary(PanelId),
    Control(NavControl),
    Spacer,
    Delimiter,
    Picker,
}

#[derive(Default)]
struct NavPlan {
    visible: Vec<Entry>,
    hidden: Vec<Entry>,
    configured_panels: Vec<Entry>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum NavMode {
    Inline,
    Wrap,
    Left,
    Right,
    Hidden,
}

impl Browser {
    pub(super) fn nav_mode(&self) -> NavMode {
        let prefs = self.prefs.borrow();
        match prefs.str("sidebar.nav_mode") {
            "hidden" => NavMode::Hidden,
            "vertical" if prefs.str("sidebar.nav_side") == "right" => NavMode::Right,
            "vertical" => NavMode::Left,
            _ if prefs.bool("sidebar.nav_inline") => NavMode::Inline,
            _ => NavMode::Wrap,
        }
    }

    pub(super) fn render_sidebar_nav(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let mode = self.nav_mode();
        let inline = mode == NavMode::Inline;
        let nav = self.plan_nav(inline);
        let width = nav_button_width(nav.visible.len(), inline);
        nav_bar_frame(&self.sidebar_appearance)
            .when(mode == NavMode::Wrap, |bar| {
                bar.flex_wrap().h_auto().min_h(scaled_px(style::NAV_HEIGHT))
            })
            .when(matches!(mode, NavMode::Left | NavMode::Right), |bar| {
                bar.flex_col()
                    .h_full()
                    .w(scaled_px(style::NAV_HEIGHT))
                    .py_1()
                    .mb_0()
            })
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                this.sidebar_scroll(WheelZone::Navigation, event, window, cx);
            }))
            .children(
                nav.visible
                    .into_iter()
                    .map(|entry| self.render_nav_entry(entry, width, cx)),
            )
            .when(self.hidden_panels_open, |bar| {
                bar.child(deferred(self.render_nav_picker(nav.hidden, mode, cx)))
            })
    }

    fn nav_target(&self, entry: Entry) -> Option<PanelShortcutTarget> {
        match entry {
            Entry::Panel(id) => Some(PanelShortcutTarget::View(Destination::Tabs(id))),
            Entry::Auxiliary(id) => self
                .auxiliary_panel(id)
                .map(|panel| PanelShortcutTarget::Auxiliary(id, panel.kind)),
            Entry::Control(NavControl::Bookmarks) => {
                Some(PanelShortcutTarget::View(Destination::Bookmarks))
            }
            Entry::Control(NavControl::History) => {
                Some(PanelShortcutTarget::View(Destination::History))
            }
            _ => None,
        }
    }

    fn plan_nav(&self, inline: bool) -> NavPlan {
        let prefs = self.prefs.borrow();
        let layout = prefs.panel_layout();
        let hide_empty = prefs.bool("sidebar.hide_empty_panels");
        let hide_unloaded = prefs.bool("sidebar.hide_unloaded_panels");
        let items =
            nav_items(prefs.str("sidebar.nav_layout")).expect("validated navigation layout");
        let mut plan = NavPlan::default();
        for item in items {
            match item {
                NavItem::Panels => {
                    for id in layout.expanded_nav_ids() {
                        if let Some(panel) = layout.find_auxiliary(id) {
                            plan.add_entry(Entry::Auxiliary(id), panel.hidden);
                        } else {
                            let hidden = self.is_nav_panel_hidden(id, hide_empty, hide_unloaded);
                            plan.add_entry(Entry::Panel(id), hidden);
                        }
                    }
                }
                NavItem::Control(NavControl::Search)
                    if prefs.str("search.bar_mode") != "dynamic" => {}
                NavItem::Control(control) => plan.visible.push(Entry::Control(control)),
                NavItem::Spacer if !inline => plan.visible.push(Entry::Spacer),
                NavItem::Delimiter if !inline => plan.visible.push(Entry::Delimiter),
                NavItem::Spacer | NavItem::Delimiter => {}
            }
        }
        plan.insert_launchers(&prefs);
        if inline {
            plan.limit_inline();
        }
        plan.insert_picker();
        plan
    }

    fn is_nav_panel_hidden(&self, panel: PanelId, hide_empty: bool, hide_unloaded: bool) -> bool {
        if self.manually_hidden_panels.contains(&panel) {
            return true;
        }
        let tabs = self.tree.panel_tab_ids(panel, true);
        if tabs.is_empty() {
            return hide_empty;
        }
        hide_unloaded && tabs.iter().all(|&id| self.is_unloaded(id))
    }

    fn render_nav_entry(&self, entry: Entry, width: f32, cx: &mut Context<Self>) -> AnyElement {
        let button = match entry {
            Entry::Panel(panel) => self.render_nav_panel(panel, false, cx),
            Entry::Auxiliary(id) => self.render_auxiliary_nav(id, false, cx),
            Entry::Control(control) => self.render_nav_control(control, false, cx),
            Entry::Picker => self.render_picker_toggle(cx),
            Entry::Spacer => return div().flex_1().into_any_element(),
            Entry::Delimiter => {
                return div()
                    .w(scaled_px(style::NAV_CONTROL_SPACER))
                    .h(scaled_px(style::NAV_ICON))
                    .border_l_1()
                    .border_color(self.sidebar_appearance.indent_line())
                    .into_any_element();
            }
        };
        button.w(scaled_px(width)).into_any_element()
    }

    fn render_nav_panel(&self, id: PanelId, picker: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let panel = self.panel(id);
        let appearance = &self.sidebar_appearance;
        let color = appearance.marker_color(panel.color);
        let active = self.sidebar_destination() == Destination::Tabs(id);
        let label = SharedString::from(panel.name.clone());
        let button = nav_item_button(
            appearance,
            ("panel", id),
            render_panel_glyph(&panel, color),
            color,
            label.clone(),
            active,
            picker,
        );
        self.decorate_panel_button(button, id, picker, cx)
            .map(|button| self.bind_panel_drag(button, id, label, cx))
            .map(|button| self.register_panel_transfer(button, id, cx))
            .map(|button| self.bind_nav_control_drop(button, "panels", cx))
            .map(|button| self.bind_panel_button(button, id, picker, cx))
    }

    fn decorate_panel_button(
        &self,
        button: Stateful<Div>,
        id: PanelId,
        picker: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let count = self.nav_panel_count(id);
        let show_updates = self.prefs.borrow().bool("sidebar.nav_counts");
        let updates = show_updates
            .then(|| self.panel_update_count(id))
            .filter(|&count| count != 0);
        button
            .when(self.commands.selected_panel == Some(id), |button| {
                button.border_1().border_color(style::accent())
            })
            .when_some(count, |button, count| {
                button.child(count_badge(
                    count,
                    picker,
                    self.sidebar_appearance.frame_fg(),
                ))
            })
            .when_some(updates, |button, updates| {
                button.child(panel_update_badge(updates))
            })
            .children(self.render_panel_audio(id, cx))
            .when(self.panel_has_urgent_badge(id), |button| {
                button.child(urgent_dot())
            })
    }

    fn bind_panel_drag(
        &self,
        button: Stateful<Div>,
        id: PanelId,
        label: SharedString,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        button
            .on_drag(
                DraggedPanel(id),
                panel_drag_preview(label, &self.sidebar_appearance),
            )
            .drag_over::<DraggedPanel>(|style, _, _, _| {
                style.border_1().border_color(style::accent())
            })
            .on_drop(cx.listener(move |this, dragged: &DraggedPanel, _, cx| {
                this.reorder_panels(dragged.0, id, cx)
            }))
    }

    fn bind_panel_button(
        &self,
        button: Stateful<Div>,
        panel: PanelId,
        picker: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        button
            .drag_over::<DraggedTab>(|style, _, _, _| {
                style.border_1().border_color(style::accent())
            })
            .on_drag_move(cx.listener(
                move |this, event: &DragMoveEvent<DraggedTab>, window, cx| {
                    this.update_nav_drag_hover(
                        event,
                        super::tab_drag::HoverTarget::Panel(panel),
                        window,
                        cx,
                    );
                },
            ))
            .on_drop(cx.listener(move |this, dragged: &DraggedTab, window, cx| {
                for &tab in dragged.roots() {
                    this.drop_tab_on_panel(tab, panel, window, cx);
                }
            }))
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseUpEvent, window, cx| {
                    this.hidden_panels_open = false;
                    this.open_tab_menu(Target::Panel(panel), event.position, window, cx);
                }),
            )
            .when(!picker, |button| {
                button.on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, window, cx| {
                        if !this.convert_middle_clicked_tabs_panel(panel, window, cx) {
                            this.panel_button_middle(panel, window, cx);
                        }
                    }),
                )
            })
            .on_click(cx.listener(move |this, _, window, cx| {
                this.hidden_panels_open = false;
                if picker {
                    this.manually_hidden_panels.remove(&panel);
                    this.select_panel(panel, window, cx);
                } else {
                    this.panel_button_click(panel, window, cx);
                }
            }))
    }

    fn nav_panel_count(&self, panel: PanelId) -> Option<String> {
        if !self.prefs.borrow().bool("sidebar.nav_counts") {
            return None;
        }
        let count = self.tree.count(panel);
        let Some(query) = self.sidebar_search.needle() else {
            return (count != 0).then(|| count.to_string());
        };
        let matches = self
            .tree
            .panel_tab_ids(panel, false)
            .into_iter()
            .filter(|&id| self.tab_matches_search(id, query))
            .count();
        (count != 0).then(|| format!("{matches}/{count}"))
    }

    fn render_picker_toggle(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        nav_button(
            &self.sidebar_appearance,
            "hidden-panels",
            icon::EXPAND,
            self.sidebar_appearance.toolbar_fg(),
            self.hidden_panels_open,
        )
        .on_drag_move(
            cx.listener(|this, event: &DragMoveEvent<DraggedTab>, window, cx| {
                this.update_nav_drag_hover(
                    event,
                    super::tab_drag::HoverTarget::HiddenPanels,
                    window,
                    cx,
                );
            }),
        )
        .tooltip(|window, cx| Tooltip::new("Hidden panels").build(window, cx))
        .on_click(cx.listener(|this, _, _, cx| {
            this.hidden_panels_open = !this.hidden_panels_open;
            cx.notify();
        }))
    }

    fn render_nav_picker(
        &self,
        hidden: Vec<Entry>,
        mode: NavMode,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let button = |entry, cx: &mut Context<Self>| match entry {
            Entry::Panel(id) => self.render_nav_panel(id, true, cx),
            Entry::Auxiliary(id) => self.render_auxiliary_nav(id, true, cx),
            Entry::Control(control) => self.render_nav_control(control, true, cx),
            Entry::Picker | Entry::Spacer | Entry::Delimiter => {
                unreachable!("only buttons overflow")
            }
        };
        v_flex()
            .id("hidden-panels")
            .absolute()
            .when(matches!(mode, NavMode::Inline | NavMode::Wrap), |picker| {
                picker.top_full().left(scaled_px(style::MARGIN))
            })
            .when(mode == NavMode::Left, |picker| picker.top_0().left_full())
            .when(mode == NavMode::Right, |picker| picker.top_0().right_full())
            .w(scaled_px(style::SIDEBAR_WIDTH - 2. * style::MARGIN))
            .max_h(scaled_px(style::NAV_PICKER_MAX_HEIGHT))
            .overflow_y_scroll()
            .track_scroll(&self.commands.picker_scroll)
            .p(scaled_px(style::MARGIN))
            .gap(scaled_px(style::MARGIN))
            .rounded(scaled_px(style::RADIUS))
            .bg(self.sidebar_appearance.toolbar_bg())
            .shadow_lg()
            .occlude()
            .on_mouse_down_out(cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                if !position_in_nav(mode, event.position) {
                    this.hidden_panels_open = false;
                    cx.notify();
                }
            }))
            .children(hidden.into_iter().map(|entry| button(entry, cx)))
    }

    fn render_nav_control(
        &self,
        control: NavControl,
        picker: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (label, asset, active) = self.nav_control_content(control);
        nav_item_button(
            &self.sidebar_appearance,
            ("nav-control", control as usize),
            icon_svg(asset, style::NAV_ICON, self.sidebar_appearance.toolbar_fg())
                .into_any_element(),
            self.sidebar_appearance.toolbar_fg(),
            label.into(),
            active,
            picker,
        )
        .when(
            self.commands
                .selected_auxiliary
                .is_some_and(|selected| Some(selected) == self.nav_target(Entry::Control(control))),
            |button| button.border_1().border_color(style::accent()),
        )
        .when(control == NavControl::AddPanel, |button| {
            button.on_mouse_up(
                MouseButton::Right,
                cx.listener(|this, event: &MouseUpEvent, window, cx| {
                    this.open_tab_menu(Target::AddPanel, event.position, window, cx);
                }),
            )
        })
        .map(|button| self.bind_nav_control_drag(button, control, label, cx))
        .when(control == NavControl::Bookmarks, |button| {
            self.bind_bookmark_nav_hover(button, None, cx)
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(|this, _, window, cx| {
                        this.convert_middle_clicked_bookmarks(None, window, cx);
                    }),
                )
        })
        .when(control == NavControl::Remute, |control| {
            control
                .on_mouse_up(
                    MouseButton::Middle,
                    cx.listener(|this, _, _, cx| this.toggle_nav_audio(None, cx)),
                )
                .on_mouse_up(
                    MouseButton::Right,
                    cx.listener(|this, _, window, cx| this.select_audible_tab(window, cx)),
                )
        })
        .on_click(cx.listener(move |this, _, window, cx| {
            this.hidden_panels_open = false;
            this.apply_nav_control(control, window, cx);
            cx.notify();
        }))
    }

    fn nav_control_content(&self, control: NavControl) -> (&'static str, &'static [u8], bool) {
        match control {
            NavControl::AddPanel => ("New panel", ADD_PANEL, false),
            NavControl::Settings => ("Settings", icon::SETTINGS, false),
            NavControl::Search => ("Search tabs", icon::SEARCH, self.sidebar_search_visible()),
            NavControl::Remute => (
                "Remute audio tabs",
                if self.tabs.values().any(|tab| tab.muted) {
                    MUTED
                } else {
                    REMUTE
                },
                false,
            ),
            NavControl::Collapse => ("Collapse inactive branches", COLLAPSE, false),
            NavControl::Expand => ("Expand all branches", EXPAND, false),
            NavControl::Bookmarks => (
                "Bookmarks",
                BOOKMARKS,
                self.sidebar_destination() == Destination::Bookmarks,
            ),
            NavControl::History => (
                "History",
                icon::CLOCK,
                self.sidebar_destination() == Destination::History,
            ),
            NavControl::RecentlyClosed => ("Recently closed", RECENT, self.nav_popups.recent_open),
        }
    }

    fn apply_nav_control(
        &mut self,
        control: NavControl,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match control {
            NavControl::AddPanel => self.create_panel_popup(Vec::new(), window, cx),
            NavControl::Settings => self.open_config(window, cx),
            NavControl::Search => self.toggle_sidebar_search(&ToggleSearch, window, cx),
            NavControl::Remute => self.remute_audio_tabs(cx),
            NavControl::Collapse => self.fold_nav_panel(true, cx),
            NavControl::Expand => self.fold_nav_panel(false, cx),
            NavControl::Bookmarks => self.select_bookmarks_launcher(window, cx),
            NavControl::History => self.toggle_history(window, cx),
            NavControl::RecentlyClosed => self.toggle_recently_closed(window, cx),
        }
    }

    fn select_bookmarks_launcher(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.sidebar_destination() == Destination::Bookmarks
            && self.active_auxiliary_panel().is_none()
        {
            self.bookmarks_reclick(cx);
            return;
        }
        self.open_bookmarks_subpanel(window, cx);
    }

    fn render_auxiliary_nav(
        &self,
        id: PanelId,
        picker: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let panel = self
            .auxiliary_panel(id)
            .expect("registered auxiliary panel");
        let active = self
            .active_auxiliary_panel()
            .is_some_and(|current| current.id == id);
        let color = self.sidebar_appearance.marker_color(panel.color);
        let button = nav_item_button(
            &self.sidebar_appearance,
            ("aux-nav", id),
            icon_svg(panel.icon.asset(), style::NAV_ICON, color).into_any_element(),
            color,
            panel.name.into(),
            active,
            picker,
        )
        .when(
            self.commands.selected_auxiliary
                == Some(PanelShortcutTarget::Auxiliary(id, panel.kind)),
            |button| button.border_1().border_color(style::accent()),
        )
        .on_mouse_up(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseUpEvent, window, cx| {
                if panel.kind == AuxiliaryPanelKind::Bookmarks {
                    this.open_auxiliary_panel_menu(id, event.position, window, cx);
                } else {
                    this.open_tab_menu(Target::Auxiliary(id), event.position, window, cx);
                }
            }),
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            this.hidden_panels_open = false;
            if picker {
                this.set_auxiliary_panel_hidden(id, false, cx);
            }
            if active && panel.kind == AuxiliaryPanelKind::Bookmarks {
                this.bookmarks_reclick(cx);
            } else {
                this.select_auxiliary_panel(id, window, cx);
            }
        }));
        if panel.kind == AuxiliaryPanelKind::Bookmarks {
            let button = self
                .bind_bookmark_nav_hover(button, Some(id), cx)
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, window, cx| {
                        this.convert_middle_clicked_bookmarks(Some(id), window, cx);
                    }),
                );
            self.register_bookmark_panel_drop(button, panel.root, cx)
        } else {
            button
        }
    }

    fn bookmarks_reclick(&self, cx: &mut Context<Self>) {
        if self.prefs.borrow().str("sidebar.active_bookmarks_click") == "scroll" {
            self.scroll_bookmarks_to_edge(cx);
        }
    }

    fn fold_nav_panel(&mut self, collapse: bool, cx: &mut Context<Self>) {
        match (self.sidebar_destination(), collapse) {
            (Destination::Tabs(panel), true) => self.collapse_tab_branches(panel, cx),
            (Destination::Tabs(panel), false) => self.tree.expand_panel(panel),
            (Destination::Bookmarks, true) => self.collapse_bookmark_folders(cx),
            (Destination::Bookmarks, false) => self.expand_bookmark_folders(cx),
            (Destination::History, _) => return,
        }
        self.session_changed(cx);
    }

    fn remute_audio_tabs(&mut self, cx: &mut Context<Self>) {
        let audible = self.audible_tabs();
        if !audible.is_empty() {
            self.mute_tabs(&audible, true, cx);
            return;
        }
        let muted: Vec<_> = self
            .tabs
            .iter()
            .filter(|(_, tab)| tab.muted)
            .map(|(&id, _)| id)
            .collect();
        self.mute_tabs(&muted, false, cx);
    }

    fn audible_tabs(&self) -> Vec<crate::engine::TabId> {
        let tabs = self.tree.pinned().into_iter().chain(
            self.panel_ids()
                .into_iter()
                .flat_map(|id| self.tree.panel_tab_ids(id, false)),
        );
        tabs.filter(|id| {
            self.tabs
                .get(id)
                .is_some_and(|tab| tab.playing && !tab.muted)
        })
        .collect()
    }

    fn select_audible_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(&id) = self.audible_tabs().first() {
            self.select_tab(id, window, cx);
        }
    }
}

impl NavPlan {
    fn add_entry(&mut self, entry: Entry, hidden: bool) {
        self.configured_panels.push(entry);
        if hidden {
            self.hidden.push(entry);
        } else {
            self.visible.push(entry);
        }
    }

    fn insert_launchers(&mut self, prefs: &crate::prefs::Prefs) {
        let position = self
            .visible
            .iter()
            .position(|item| *item == Entry::Control(NavControl::Settings))
            .unwrap_or(self.visible.len());
        let shortcuts = [
            ("sidebar.subpanel_bookmarks", NavControl::Bookmarks),
            ("sidebar.subpanel_history", NavControl::History),
        ];
        let launchers = shortcuts
            .into_iter()
            .filter(|(key, control)| {
                prefs.bool(key) && !self.visible.contains(&Entry::Control(*control))
            })
            .map(|(_, control)| Entry::Control(control));
        let launchers: Vec<_> = launchers.collect();
        self.visible.splice(position..position, launchers);
        if prefs.bool("sidebar.subpanel_history") && prefs.bool("sidebar.history_subpanel") {
            self.hidden.push(Entry::Control(NavControl::History));
        }
        let recent = Entry::Control(NavControl::RecentlyClosed);
        if prefs.bool("sidebar.subpanel_recently_closed") && !self.visible.contains(&recent) {
            self.hidden.push(Entry::Control(NavControl::RecentlyClosed));
        }
    }

    fn limit_inline(&mut self) {
        let capacity = ((style::SIDEBAR_WIDTH - style::GRID_INSET - style::MARGIN
            + style::GRID_GAP)
            / (style::NAV_MIN_INLINE_BUTTON + style::GRID_GAP)) as usize;
        if self.visible.len() <= capacity && self.hidden.is_empty() {
            return;
        }
        while self.visible.len() >= capacity {
            let overflow = self.inline_overflow_index();
            self.hidden.push(self.visible.remove(overflow));
        }
    }

    fn inline_overflow_index(&self) -> usize {
        let subpanel = self.visible.iter().position(|item| {
            matches!(
                item,
                Entry::Control(NavControl::Bookmarks | NavControl::History)
            )
        });
        subpanel
            .or_else(|| {
                self.visible
                    .iter()
                    .rposition(|item| matches!(item, Entry::Panel(_)))
            })
            .unwrap_or(0)
    }

    fn insert_picker(&mut self) {
        if self.hidden.is_empty() {
            return;
        }
        let after_panels = self
            .visible
            .iter()
            .rposition(|item| matches!(item, Entry::Panel(_)))
            .map_or(0, |index| index + 1);
        self.visible.insert(after_panels, Entry::Picker);
    }
}

fn render_panel_glyph(panel: &Panel, color: Rgba) -> AnyElement {
    let size = scaled_px(style::NAV_ICON);
    match &panel.custom_icon {
        Some(CustomPanelIcon::Text(value)) => div()
            .text_size(size)
            .text_color(color)
            .child(value.clone())
            .into_any_element(),
        Some(CustomPanelIcon::File(path))
            if path
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("svg")) =>
        {
            svg()
                .external_path(path.to_string_lossy().to_string())
                .size(size)
                .text_color(color)
                .into_any_element()
        }
        Some(CustomPanelIcon::File(path)) => img(path.clone()).size(size).into_any_element(),
        None => icon_svg(panel.icon.asset(), style::NAV_ICON, color).into_any_element(),
    }
}

fn panel_update_badge(count: usize) -> Div {
    div()
        .absolute()
        .left_0()
        .top_0()
        .text_size(scaled_px(style::NAV_COUNT_FONT))
        .text_color(style::accent())
        .child(count.to_string())
}

fn position_in_nav(mode: NavMode, position: Point<Pixels>) -> bool {
    let width = scaled_px(style::SIDEBAR_WIDTH);
    let rail = scaled_px(style::NAV_HEIGHT);
    match mode {
        NavMode::Left => position.x < rail,
        NavMode::Right => position.x >= width - rail && position.x < width,
        NavMode::Inline | NavMode::Wrap => {
            position.x < width && position.y < scaled_px(style::SIDEBAR_TOP) + rail
        }
        NavMode::Hidden => false,
    }
}

fn count_badge(count: String, picker: bool, color: Rgba) -> Div {
    div()
        .absolute()
        .top_0()
        .right(scaled_px(if picker { style::MARGIN } else { 0. }))
        .text_size(scaled_px(style::NAV_COUNT_FONT))
        .line_height(scaled_px(style::NAV_COUNT_LINE))
        .font_weight(FontWeight::MEDIUM)
        .text_color(color)
        .child(count)
}

fn nav_item_button(
    appearance: &SidebarAppearance,
    id: impl Into<ElementId>,
    glyph: AnyElement,
    color: Rgba,
    label: SharedString,
    active: bool,
    picker: bool,
) -> Stateful<Div> {
    if picker {
        return nav_button_content(appearance, id, glyph, active)
            .w_full()
            .justify_start()
            .pl_2()
            .gap_2()
            .child(div().min_w_0().truncate().text_color(color).child(label));
    }
    nav_button_content(appearance, id, glyph, active)
        .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
}

fn panel_drag_preview(
    label: SharedString,
    appearance: &SidebarAppearance,
) -> impl Fn(&DraggedPanel, Point<Pixels>, &mut Window, &mut App) -> Entity<PanelDragPreview> + 'static
{
    let background = appearance.toolbar_bg();
    let foreground = appearance.toolbar_fg();
    move |_, _, _, cx| {
        cx.new(|_| PanelDragPreview {
            label: label.clone(),
            background,
            foreground,
        })
    }
}

struct PanelDragPreview {
    label: SharedString,
    background: Rgba,
    foreground: Rgba,
}

impl Render for PanelDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .px_2()
            .py_1()
            .rounded(scaled_px(style::RADIUS))
            .bg(self.background)
            .text_color(self.foreground)
            .child(self.label.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::{Entry, NavControl, NavPlan};

    #[test]
    fn inline_panel_nav_keeps_four_panels_and_places_auxiliary_launchers_in_picker() {
        use Entry::{Control, Panel, Picker};
        use NavControl::{AddPanel, Bookmarks, History, RecentlyClosed, Settings};
        let mut plan = NavPlan {
            visible: vec![
                Panel(0),
                Panel(1),
                Panel(2),
                Panel(3),
                Control(AddPanel),
                Control(Bookmarks),
                Control(History),
                Control(Settings),
            ],
            hidden: vec![Control(RecentlyClosed)],
            ..NavPlan::default()
        };
        plan.limit_inline();
        plan.insert_picker();
        assert_eq!(
            plan.visible,
            [
                Panel(0),
                Panel(1),
                Panel(2),
                Panel(3),
                Picker,
                Control(AddPanel),
                Control(Settings)
            ]
        );
        assert_eq!(
            plan.hidden,
            [
                Control(RecentlyClosed),
                Control(Bookmarks),
                Control(History)
            ]
        );
    }
}

fn nav_button_width(count: usize, inline: bool) -> f32 {
    if !inline || count == 0 {
        return style::NAV_BUTTON;
    }
    let width = style::SIDEBAR_WIDTH - style::GRID_INSET - style::MARGIN;
    let slots = count as f32;
    let total_gaps = (slots - 1.) * style::GRID_GAP;
    style::NAV_BUTTON.min(((width - total_gaps) / slots).floor())
}
