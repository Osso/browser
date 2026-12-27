//! Sidebar nav layout, panel drag reordering, and optional launcher buttons.

mod audio;
mod counts;
mod keyboard;
mod order;
mod plan;
mod popups;
mod subpanels;

#[cfg(not(feature = "bookmarks"))]
use counts::count_badge;
#[cfg(feature = "bookmarks")]
use counts::{BookmarkNavCounts, count_badge};
use order::{control_token, panel_token};
use plan::{Entry, NavPlan};

use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_widgets::Metal as _;

use super::appearance::SidebarAppearance;
use super::commands::PanelShortcutTarget;
use super::mouse::WheelZone;
use super::sidebar::{DraggedTab, icon_svg, nav_bar_frame, nav_button, nav_button_content};
use super::sidebar_search::Destination;
use super::style::{self, icon, scaled_px};
use super::tab_adornments::urgent_dot;
use super::tab_menu::Target;
use super::{Browser, ToggleSearch};
use crate::browser::controls::sidebar_palette;
#[cfg(feature = "bookmarks")]
use crate::panel_layout::AuxiliaryPanelKind;
use crate::panel_layout::{CustomPanelIcon, NavControl, PanelIcon};
use crate::prefs::Prefs;
use crate::tabs::PanelId;

#[cfg(feature = "bookmarks")]
const BOOKMARKS: &[u8] = super::bookmarks_panel::BOOKMARKS_NAV;
const RECENT: &[u8] = include_bytes!("../../assets/icons/clock-arrow.svg");
const ADD_PANEL: &[u8] = include_bytes!("../../assets/icons/add-tabs-panel.svg");
const REMUTE: &[u8] = include_bytes!("../../assets/icons/loud.svg");
const MUTED: &[u8] = include_bytes!("../../assets/icons/mute.svg");
const COLLAPSE: &[u8] = include_bytes!("../../assets/icons/collapse-all.svg");
const EXPAND: &[u8] = include_bytes!("../../assets/icons/expand-all.svg");

pub(super) use popups::NavPopups;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum NavMode {
    Inline,
    Wrap,
    Left,
    Right,
    Hidden,
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum ControlPlacement {
    Nav,
    Picker,
    Footer,
}

impl NavMode {
    pub(super) fn is_horizontal(self) -> bool {
        matches!(self, Self::Inline | Self::Wrap)
    }

    fn read(prefs: &Prefs) -> Self {
        match prefs.str("sidebar.nav_mode") {
            "hidden" => Self::Hidden,
            "vertical" if prefs.str("sidebar.nav_side") == "right" => Self::Right,
            "vertical" => Self::Left,
            _ if prefs.bool("sidebar.nav_inline") => Self::Inline,
            _ => Self::Wrap,
        }
    }
}

impl Browser {
    pub(super) fn nav_mode(&self) -> NavMode {
        NavMode::read(&self.prefs.borrow())
    }

    pub(super) fn render_sidebar_nav(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let mode = self.nav_mode();
        let inline = mode == NavMode::Inline;
        let height = window.viewport_size().height - scaled_px(style::SIDEBAR_TOP);
        self.nav_popups.vertical_height.set(height);
        let nav = self.plan_nav(mode);
        #[cfg(feature = "bookmarks")]
        let bookmark_counts = BookmarkNavCounts::new(&self.bookmarks.tree);
        let tokens = self.nav_layout_tokens();
        let has_picker = !nav.hidden.is_empty();
        let width = nav_button_width(nav.visible.len(), inline);
        let header_height = scaled_px(style::TOOLBAR_HEIGHT);
        nav_bar_frame(&self.sidebar_appearance)
            .when(inline, |bar| bar.h(header_height))
            .when(mode == NavMode::Wrap, |bar| {
                let (top, bottom) = wrapped_header_padding(header_height, window.scale_factor());
                bar.flex_wrap().min_h(header_height).pt(top).pb(bottom)
            })
            .when(matches!(mode, NavMode::Left | NavMode::Right), |bar| {
                bar.flex_col()
                    .h_full()
                    .w(scaled_px(style::NAV_HEIGHT))
                    .py(scaled_px(style::MARGIN))
                    .mb_0()
            })
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                this.sidebar_scroll(WheelZone::Navigation, event, window, cx);
            }))
            .children(nav.visible.into_iter().map(|entry| {
                self.render_nav_entry(
                    entry,
                    width,
                    mode,
                    &tokens,
                    #[cfg(feature = "bookmarks")]
                    &bookmark_counts,
                    cx,
                )
            }))
            .when(self.hidden_panels_open && has_picker, |bar| {
                bar.child(deferred(self.render_nav_picker(
                    nav.hidden,
                    mode,
                    #[cfg(feature = "bookmarks")]
                    &bookmark_counts,
                    cx,
                )))
            })
    }

    fn nav_target(&self, entry: Entry) -> Option<PanelShortcutTarget> {
        match entry {
            Entry::Panel(id) => Some(PanelShortcutTarget::View(Destination::Tabs(id))),
            Entry::Auxiliary(id) => self
                .auxiliary_panel(id)
                .map(|panel| PanelShortcutTarget::Auxiliary(id, panel.kind)),
            #[cfg(feature = "bookmarks")]
            Entry::Control(NavControl::Bookmarks) => {
                Some(PanelShortcutTarget::View(Destination::Bookmarks))
            }
            Entry::Control(NavControl::History) => {
                Some(PanelShortcutTarget::View(Destination::History))
            }
            _ => None,
        }
    }

    fn nav_layout_tokens(&self) -> Vec<String> {
        self.prefs
            .borrow()
            .str("sidebar.nav_layout")
            .split_whitespace()
            .map(str::to_owned)
            .collect()
    }

    fn render_nav_entry(
        &self,
        entry: Entry,
        width: f32,
        mode: NavMode,
        tokens: &[String],
        #[cfg(feature = "bookmarks")] bookmark_counts: &BookmarkNavCounts<'_>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let button = match entry {
            Entry::Panel(panel) => self.render_nav_panel(panel, false, cx),
            Entry::Auxiliary(id) => {
                #[cfg(feature = "bookmarks")]
                let button = self.render_auxiliary_nav(id, false, bookmark_counts, cx);
                #[cfg(not(feature = "bookmarks"))]
                let button = self.render_auxiliary_nav(id, false, cx);
                button
            }
            Entry::Control(control) => self.render_nav_control(control, ControlPlacement::Nav, cx),
            Entry::Picker => self.render_picker_toggle(cx),
            Entry::Spacer(index) | Entry::Delimiter(index) => {
                return self
                    .render_nav_separator(entry, mode, &tokens[index], cx)
                    .into_any_element();
            }
        };
        button.w(scaled_px(width)).into_any_element()
    }

    fn render_nav_separator(
        &self,
        entry: Entry,
        mode: NavMode,
        token: &str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let vertical = matches!(mode, NavMode::Left | NavMode::Right);
        let delimiter = matches!(entry, Entry::Delimiter(_));
        let short = scaled_px(style::NAV_CONTROL_SPACER);
        let long = scaled_px(style::NAV_ICON);
        let color = self.sidebar_appearance.indent_line();
        let label = if delimiter { "Delimiter" } else { "Spacer" };
        let handle = div()
            .id(SharedString::from(token.to_owned()))
            .when(vertical, |item| item.min_h(short).w(long))
            .when(!vertical, |item| item.min_w(short).h(long))
            .when(!delimiter, |item| item.flex_1())
            .when(delimiter && vertical, |item| {
                item.h(short).border_t_1().border_color(color)
            })
            .when(delimiter && !vertical, |item| {
                item.w(short).border_l_1().border_color(color)
            })
            .tooltip(move |window, cx| Tooltip::new(label).build(window, cx));
        self.bind_nav_drag(handle, token.to_owned(), label.into(), cx)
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
            render_panel_glyph(panel.icon, panel.custom_icon.as_ref(), color),
            color,
            label.clone(),
            active,
            picker,
        );
        self.decorate_panel_button(button, id, picker, cx)
            .map(|button| self.bind_nav_drag(button, panel_token(id), label, cx))
            .map(|button| self.register_panel_transfer(button, id, cx))
            .map(|button| self.bind_panel_button(button, id, picker, cx))
    }

    fn decorate_panel_button(
        &self,
        button: Stateful<Div>,
        id: PanelId,
        picker: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let active = self.sidebar_destination() == Destination::Tabs(id);
        let count = self.nav_panel_count(id, active);
        let show_updates = self.prefs.borrow().bool("sidebar.nav_counts");
        let updates = (show_updates && !active)
            .then(|| self.panel_update_count(id))
            .filter(|&count| count != 0);
        button
            .when(self.commands.selected_panel == Some(id), |button| {
                button
                    .border_1()
                    .border_color(self.sidebar_appearance.accent_mark())
            })
            .when_some(count, |button, count| {
                button.child(count_badge(
                    count,
                    picker,
                    self.sidebar_appearance.frame_fg(),
                ))
            })
            .when_some(updates, |button, updates| {
                button.child(panel_update_badge(
                    updates,
                    self.sidebar_appearance.accent_mark(),
                ))
            })
            .children(self.render_panel_audio(id, cx))
            .when(
                self.sidebar_destination() != Destination::Tabs(id)
                    && self.panel_has_urgent_badge(id),
                |button| button.child(urgent_dot()),
            )
    }

    fn bind_panel_button(
        &self,
        button: Stateful<Div>,
        panel: PanelId,
        picker: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let accent = self.sidebar_appearance.accent_mark();
        button
            .drag_over::<DraggedTab>(move |style, _, _, _| style.border_1().border_color(accent))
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
                        #[cfg(feature = "bookmarks")]
                        if !this.convert_middle_clicked_tabs_panel(panel, window, cx) {
                            this.panel_button_middle(panel, window, cx);
                        }
                        #[cfg(not(feature = "bookmarks"))]
                        this.panel_button_middle(panel, window, cx);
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

    fn render_picker_toggle(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        nav_button(
            &self.sidebar_appearance,
            "hidden-panels",
            "Hidden panels",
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
        .map(|button| self.bind_nav_drag(button, "hdn".into(), "Hidden panels".into(), cx))
        .on_click(cx.listener(|this, _, _, cx| {
            this.hidden_panels_open = !this.hidden_panels_open;
            cx.notify();
        }))
    }

    fn render_nav_picker(
        &self,
        hidden: Vec<Entry>,
        mode: NavMode,
        #[cfg(feature = "bookmarks")] bookmark_counts: &BookmarkNavCounts<'_>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let button = |entry, cx: &mut Context<Self>| match entry {
            Entry::Panel(id) => self.render_nav_panel(id, true, cx),
            Entry::Auxiliary(id) => {
                #[cfg(feature = "bookmarks")]
                let button = self.render_auxiliary_nav(id, true, bookmark_counts, cx);
                #[cfg(not(feature = "bookmarks"))]
                let button = self.render_auxiliary_nav(id, true, cx);
                button
            }
            Entry::Control(control) => {
                self.render_nav_control(control, ControlPlacement::Picker, cx)
            }
            Entry::Picker | Entry::Spacer(_) | Entry::Delimiter(_) => {
                unreachable!("only buttons overflow")
            }
        };
        v_flex()
            .id("hidden-panels")
            .absolute()
            .when(mode.is_horizontal(), |picker| {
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
            .plate(&sidebar_palette(
                &self.sidebar_appearance,
                self.sidebar_appearance.toolbar_bg(),
                cx,
            ))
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
        placement: ControlPlacement,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (label, asset, active) = self.nav_control_content(control);
        let button = nav_item_button(
            &self.sidebar_appearance,
            ("nav-control", control as usize),
            icon_svg(asset, style::NAV_ICON, self.sidebar_appearance.toolbar_fg())
                .into_any_element(),
            self.sidebar_appearance.toolbar_fg(),
            label.into(),
            active,
            placement == ControlPlacement::Picker,
        )
        .when(
            self.commands
                .selected_auxiliary
                .is_some_and(|selected| Some(selected) == self.nav_target(Entry::Control(control))),
            |button| {
                button
                    .border_1()
                    .border_color(self.sidebar_appearance.accent_mark())
            },
        )
        .when(control == NavControl::AddPanel, |button| {
            button.on_mouse_up(
                MouseButton::Right,
                cx.listener(|this, event: &MouseUpEvent, window, cx| {
                    this.open_tab_menu(Target::AddPanel, event.position, window, cx);
                }),
            )
        })
        .when(placement != ControlPlacement::Footer, |button| {
            self.bind_nav_drag(button, control_token(control).into(), label.into(), cx)
        });
        let button = button.when_some(self.nav_control_action(control), |button, action| {
            button.aria_label(action)
        });
        #[cfg(feature = "bookmarks")]
        let button = button.when(control == NavControl::Bookmarks, |button| {
            self.bind_bookmarks_launcher(button, cx)
        });
        button
            .when(control == NavControl::Remute, |control| {
                control
                    .on_mouse_up(
                        MouseButton::Middle,
                        cx.listener(|this, _, _, cx| this.toggle_global_audio(cx)),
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

    /// What a press does, for a control whose label describes only one of its actions.
    fn nav_control_action(&self, control: NavControl) -> Option<&'static str> {
        match control {
            NavControl::Search if self.search_toggle_closes() => Some("Close search"),
            NavControl::Search => Some("Search the sidebar"),
            NavControl::Remute if self.audible_tabs().is_empty() => Some("Unmute muted tabs"),
            NavControl::Remute => Some("Mute audible tabs"),
            _ => None,
        }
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
            #[cfg(feature = "bookmarks")]
            NavControl::Bookmarks => ("Bookmarks", BOOKMARKS, self.bookmarks_launcher_active()),
            #[cfg(not(feature = "bookmarks"))]
            NavControl::Bookmarks => {
                unreachable!("bookmarks is not a nav control without the bookmarks feature")
            }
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
            #[cfg(feature = "bookmarks")]
            NavControl::Bookmarks => self.select_bookmarks_launcher(window, cx),
            #[cfg(not(feature = "bookmarks"))]
            NavControl::Bookmarks => {
                unreachable!("bookmarks is not a nav control without the bookmarks feature")
            }
            NavControl::History => self.toggle_history(window, cx),
            NavControl::RecentlyClosed => self.toggle_recently_closed(window, cx),
        }
    }

    fn render_auxiliary_nav(
        &self,
        id: PanelId,
        picker: bool,
        #[cfg(feature = "bookmarks")] bookmark_counts: &BookmarkNavCounts<'_>,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let panel = self
            .auxiliary_panel(id)
            .expect("registered auxiliary panel");
        let active = self
            .active_auxiliary_panel()
            .is_some_and(|current| current.id == id);
        let color = self.sidebar_appearance.marker_color(panel.color);
        #[cfg(feature = "bookmarks")]
        let count = self.nav_auxiliary_count(&panel, active, bookmark_counts);
        #[cfg(not(feature = "bookmarks"))]
        let count = self.nav_auxiliary_count(&panel, active);
        let label = SharedString::from(panel.name);
        let button = nav_item_button(
            &self.sidebar_appearance,
            ("aux-nav", id),
            render_panel_glyph(panel.icon, panel.custom_icon.as_ref(), color),
            color,
            label.clone(),
            active,
            picker,
        )
        .when_some(count, |button, count| {
            button.child(count_badge(
                count,
                picker,
                self.sidebar_appearance.frame_fg(),
            ))
        })
        .when(
            self.commands.selected_auxiliary
                == Some(PanelShortcutTarget::Auxiliary(id, panel.kind)),
            |button| {
                button
                    .border_1()
                    .border_color(self.sidebar_appearance.accent_mark())
            },
        )
        .on_mouse_up(
            MouseButton::Right,
            cx.listener(move |this, event: &MouseUpEvent, window, cx| {
                #[cfg(feature = "bookmarks")]
                if panel.kind == AuxiliaryPanelKind::Bookmarks {
                    this.open_auxiliary_panel_menu(id, event.position, window, cx);
                } else {
                    this.open_tab_menu(Target::Auxiliary(id), event.position, window, cx);
                }
                #[cfg(not(feature = "bookmarks"))]
                this.open_tab_menu(Target::Auxiliary(id), event.position, window, cx);
            }),
        )
        .on_click(cx.listener(move |this, _, window, cx| {
            this.hidden_panels_open = false;
            if picker {
                this.set_auxiliary_panel_hidden(id, false, cx);
            }
            #[cfg(feature = "bookmarks")]
            if active && panel.kind == AuxiliaryPanelKind::Bookmarks {
                this.bookmarks_reclick(cx);
            } else {
                this.select_auxiliary_panel(id, window, cx);
            }
            #[cfg(not(feature = "bookmarks"))]
            this.select_auxiliary_panel(id, window, cx);
        }));
        let button = self.bind_nav_drag(button, panel_token(id), label, cx);
        #[cfg(feature = "bookmarks")]
        if panel.kind == AuxiliaryPanelKind::Bookmarks {
            let button = self
                .bind_bookmark_nav_hover(button, Some(id), cx)
                .on_mouse_down(
                    MouseButton::Middle,
                    cx.listener(move |this, _, window, cx| {
                        this.convert_middle_clicked_bookmarks(Some(id), window, cx);
                    }),
                );
            return self.register_bookmark_panel_drop(button, panel.root, cx);
        }
        #[cfg(not(feature = "bookmarks"))]
        let _ = &button;
        button
    }

    #[cfg(feature = "bookmarks")]
    fn bookmarks_reclick(&self, cx: &mut Context<Self>) {
        if self.prefs.borrow().str("sidebar.active_bookmarks_click") == "scroll" {
            self.scroll_bookmarks_to_edge(cx);
        }
    }

    fn fold_nav_panel(&mut self, collapse: bool, cx: &mut Context<Self>) {
        match (self.sidebar_destination(), collapse) {
            (Destination::Tabs(panel), true) => self.collapse_tab_branches(panel, cx),
            (Destination::Tabs(panel), false) => self.tree.expand_panel(panel),
            #[cfg(feature = "bookmarks")]
            (Destination::Bookmarks, true) => self.collapse_bookmark_folders(cx),
            #[cfg(feature = "bookmarks")]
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

fn render_panel_glyph(
    preset: PanelIcon,
    custom_icon: Option<&CustomPanelIcon>,
    color: Rgba,
) -> AnyElement {
    let size = scaled_px(style::NAV_ICON);
    match custom_icon {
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
        None => icon_svg(preset.asset(), style::NAV_ICON, color).into_any_element(),
    }
}

fn panel_update_badge(count: usize, accent: Rgba) -> Div {
    div()
        .absolute()
        .left_0()
        .top_0()
        .text_size(scaled_px(style::NAV_COUNT_FONT))
        .text_color(accent)
        .child(count.to_string())
}

fn wrapped_header_padding(header_height: Pixels, output_scale: f32) -> (Pixels, Pixels) {
    // GPUI rounds absolute layout lengths to device pixels, with ties toward zero.
    let layout_height = |height: Pixels| (height.scale(output_scale).as_f32() - 0.5).ceil();
    let spare = layout_height(header_height) - layout_height(scaled_px(style::NAV_BUTTON));
    // Put the odd pixel above the row to keep the toolbar's icon axis.
    let top = (spare / 2.).ceil();
    (px(top / output_scale), px((spare - top) / output_scale))
}

fn position_in_nav(mode: NavMode, position: Point<Pixels>) -> bool {
    let width = scaled_px(style::SIDEBAR_WIDTH);
    let rail = scaled_px(style::NAV_HEIGHT);
    match mode {
        NavMode::Left => position.x < rail,
        NavMode::Right => position.x >= width - rail && position.x < width,
        NavMode::Inline | NavMode::Wrap => {
            position.x < width && position.y < scaled_px(style::TOOLBAR_HEIGHT)
        }
        NavMode::Hidden => false,
    }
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
        return nav_button_content(appearance, id, label.clone(), glyph, active)
            .w_full()
            .justify_start()
            .pl_2()
            .gap_2()
            .child(div().min_w_0().truncate().text_color(color).child(label));
    }
    nav_button_content(appearance, id, label.clone(), glyph, active)
        .tooltip(move |window, cx| Tooltip::new(label.clone()).build(window, cx))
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

fn nav_button_width(count: usize, inline: bool) -> f32 {
    if !inline || count == 0 {
        return style::NAV_BUTTON;
    }
    let width = style::SIDEBAR_WIDTH - style::GRID_INSET - style::MARGIN;
    let slots = count as f32;
    let total_gaps = (slots - 1.) * style::GRID_GAP;
    style::NAV_BUTTON.min(((width - total_gaps) / slots).floor())
}

#[cfg(test)]
mod tests {
    use super::{NavMode, nav_button_width, position_in_nav};
    use crate::browser::style::{NAV_HEIGHT, SIDEBAR_WIDTH, TOOLBAR_HEIGHT};
    use gpui_kit::{point, px};

    #[test]
    fn pointer_counts_as_in_the_nav_bar_only_inside_its_mode_edge() {
        let at = |mode, x: f32, y: f32| position_in_nav(mode, point(px(x), px(y)));
        let right_rail = SIDEBAR_WIDTH - NAV_HEIGHT;
        assert!(at(NavMode::Left, NAV_HEIGHT - 0.5, 500.));
        assert!(!at(NavMode::Left, NAV_HEIGHT, 500.));
        assert!(at(NavMode::Right, right_rail, 500.));
        assert!(!at(NavMode::Right, right_rail - 0.5, 500.));
        assert!(!at(NavMode::Right, SIDEBAR_WIDTH, 500.));
        for mode in [NavMode::Inline, NavMode::Wrap] {
            assert!(at(mode, SIDEBAR_WIDTH - 0.5, TOOLBAR_HEIGHT - 0.5));
            assert!(!at(mode, SIDEBAR_WIDTH - 0.5, TOOLBAR_HEIGHT));
            assert!(!at(mode, SIDEBAR_WIDTH, 0.));
        }
        assert!(!at(NavMode::Hidden, 0., 0.));
    }
    use crate::prefs::{PrefValue, Prefs};

    #[test]
    fn nav_mode_follows_the_mode_side_and_inline_prefs() {
        let read = |values: &[(&str, PrefValue)]| {
            let dir = tempfile::tempdir().unwrap();
            let mut prefs = Prefs::load(dir.path().join("prefs.toml")).unwrap();
            for (key, value) in values {
                prefs.set(key, value.clone()).unwrap();
            }
            NavMode::read(&prefs)
        };
        let text = |value: &str| PrefValue::Str(value.into());
        let modes = [
            read(&[("sidebar.nav_mode", text("hidden"))]),
            read(&[
                ("sidebar.nav_mode", text("vertical")),
                ("sidebar.nav_side", text("left")),
            ]),
            read(&[
                ("sidebar.nav_mode", text("vertical")),
                ("sidebar.nav_side", text("right")),
            ]),
            read(&[
                ("sidebar.nav_mode", text("horizontal")),
                ("sidebar.nav_inline", PrefValue::Bool(true)),
            ]),
            read(&[
                ("sidebar.nav_mode", text("horizontal")),
                ("sidebar.nav_inline", PrefValue::Bool(false)),
            ]),
        ];
        assert!(
            modes
                == [
                    NavMode::Hidden,
                    NavMode::Left,
                    NavMode::Right,
                    NavMode::Inline,
                    NavMode::Wrap
                ]
        );
    }

    #[test]
    fn inline_nav_buttons_shrink_to_whole_pixels_only_when_they_overflow() {
        let widths = [
            (1, true),
            (6, true),
            (7, true),
            (8, true),
            (12, false),
            (0, true),
        ]
        .map(|(count, inline)| nav_button_width(count, inline));
        // The 199px row fits six 30px buttons with 3px gaps; seven need 25px, eight 22px.
        assert_eq!(widths, [30., 30., 25., 22., 30., 30.]);
    }
}
