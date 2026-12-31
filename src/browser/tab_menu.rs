//! Sidebar context menus, positioned in the browser's composition overlay.

mod actions;
#[cfg(feature = "containers")]
mod containers;
mod keyboard;
mod layout;
mod operations;
mod page;
#[cfg(feature = "panels")]
mod panel;
mod paste;
mod sorting;

use layout::{NamedRow, NamedTool};
use operations::RelatedTabs;

#[cfg(feature = "bookmarks")]
pub(super) use paste::captured_link;
pub(super) use sorting::SortKey;
use sorting::sort_submenu;

use std::borrow::Cow;

use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use gpui_widgets::{Button, Metal as _, Palette};

use super::Browser;
#[cfg(feature = "bookmarks")]
use super::bookmarks_panel::bookmark_star_svg;
use super::style::{self, menu as theme, scaled_px};
#[cfg(feature = "containers")]
use crate::containers::{Container, ContainerId};
use crate::engine::TabId;
#[cfg(feature = "containers")]
use crate::prefs::menu::IGNORE_CONTAINERS;
use crate::prefs::menu::TAB_LAYOUT;
#[cfg(feature = "containers")]
use crate::prefs::menu::parse_container_rules;
use crate::tabs::PanelId;

pub(super) use actions::{GROUP_URL, TitleEdit};

pub(super) struct TabMenu {
    anchor: Point<Pixels>,
    target: Target,
    focus: FocusHandle,
    trail: Vec<usize>,
}

#[derive(Clone)]
pub(super) enum Target {
    Page(page::PageTarget),
    OssoPage(TabId),
    Tab(TabId),
    #[cfg(feature = "panels")]
    Panel(PanelId),
    #[cfg(feature = "panels")]
    NewTab(PanelId),
    #[cfg(feature = "panels")]
    Auxiliary(PanelId),
    #[cfg(feature = "panels")]
    AddPanel,
}

struct Menu {
    tools: Vec<Tool>,
    rows: Vec<Row>,
}

struct Tool {
    label: &'static str,
    icon: Cow<'static, [u8]>,
    action: Option<Action>,
}

struct Item {
    label: SharedString,
    color: Option<u32>,
    icon: Option<(crate::panel_layout::PanelIcon, Rgba)>,
    entry: Entry,
}

enum Entry {
    #[cfg(feature = "containers")]
    Info,
    Run(Option<Action>),
    Submenu(Menu),
}

enum Row {
    Item(Item),
    Separator,
}

#[derive(Clone)]
pub(super) enum Action {
    PageItem {
        id: u32,
        paste: bool,
    },
    PageBack,
    PageForward,
    Undo,
    Mute(bool),
    Reload,
    #[cfg(feature = "bookmarks")]
    Bookmark,
    #[cfg(feature = "bookmarks")]
    SavePanelBookmarks(PanelId, bool),
    #[cfg(feature = "bookmarks")]
    SavePanelBookmarksAt(PanelId),
    #[cfg(feature = "bookmarks")]
    RestorePanelBookmarks(PanelId),
    #[cfg(feature = "bookmarks")]
    LinkPanelBookmarks(PanelId),
    #[cfg(feature = "bookmarks")]
    UnlinkPanelBookmarks(PanelId),
    #[cfg(feature = "panels")]
    Move(PanelId),
    #[cfg(feature = "panels")]
    MoveToNewPanel,
    #[cfg(feature = "panels")]
    NewPanel,
    #[cfg(feature = "panels")]
    EditPanel(PanelId),
    #[cfg(feature = "panels")]
    EditPanelInSidebar(PanelId),
    #[cfg(feature = "panels")]
    RemovePanel(PanelId),
    MoveToNewWindow,
    ReopenInNewWindow,
    ReopenInWindow,
    CopyInWindow,
    ChooseWindow,
    #[cfg(feature = "containers")]
    SetContainer(Option<ContainerId>),
    #[cfg(feature = "containers")]
    ReopenInNewContainer,
    #[cfg(feature = "containers")]
    CopyInContainer(Option<ContainerId>),
    #[cfg(feature = "panels")]
    ConfigureSite(TabId),
    #[cfg(feature = "containers")]
    NewInContainer(Option<ContainerId>),
    #[cfg(feature = "containers")]
    CreateContainer,
    #[cfg(feature = "containers")]
    ManageContainers,
    #[cfg(feature = "panels")]
    ManageShortcuts,
    #[cfg(feature = "panels")]
    CreateAuxiliary(crate::panel_layout::AuxiliaryPanelKind),
    #[cfg(feature = "panels")]
    EditAuxiliary,
    #[cfg(feature = "panels")]
    HideAuxiliary,
    #[cfg(feature = "panels")]
    RemoveAuxiliary,
    Color(Option<u32>),
    Sort(SortKey, bool),
    SortTree(SortKey, bool),
    Pin(bool),
    KeepLoaded(bool),
    ReopenWithEngine {
        osso: bool,
    },
    Duplicate,
    Unload,
    #[cfg(feature = "panels")]
    UnloadBulk,
    Copy(CopyField),
    EditTitle,
    Group,
    Flatten,
    Close,
    #[cfg(feature = "panels")]
    SelectAll(PanelId),
    #[cfg(feature = "panels")]
    Collapse(PanelId),
    CloseDuplicates,
    #[cfg(feature = "panels")]
    HidePanel(PanelId),
    EditMenu(&'static str),
    CopyTemplate(String),
    ClearSiteCookies,
    Paste(Option<PanelId>),
    Related(RelatedTabs),
}

#[derive(Clone, Copy)]
pub(super) enum CopyField {
    Url,
    Title,
}

impl Action {
    fn for_menu_click(&self, modifiers: Modifiers) -> Self {
        match self {
            Self::Sort(key, reverse) if modifiers.alt => Self::SortTree(*key, *reverse),
            #[cfg(feature = "panels")]
            Self::EditPanel(panel) if modifiers.alt => Self::EditPanelInSidebar(*panel),
            #[cfg(feature = "panels")]
            Self::EditPanelInSidebar(panel) if modifiers.alt => Self::EditPanel(*panel),
            #[cfg(feature = "bookmarks")]
            Self::SavePanelBookmarks(panel, false) if modifiers.alt => {
                Self::SavePanelBookmarksAt(*panel)
            }
            action => action.clone(),
        }
    }
}

impl Row {
    fn action(label: impl Into<SharedString>, action: Action) -> Self {
        Self::conditional(label, true, action)
    }

    fn conditional(label: impl Into<SharedString>, enabled: bool, action: Action) -> Self {
        Self::run(label, enabled.then_some(action))
    }

    fn run(label: impl Into<SharedString>, action: Option<Action>) -> Self {
        Self::Item(Item {
            label: label.into(),
            color: None,
            icon: None,
            entry: Entry::Run(action),
        })
    }

    fn submenu(label: impl Into<SharedString>, rows: Vec<Self>) -> Self {
        let menu = Menu {
            tools: Vec::new(),
            rows,
        };
        Self::Item(Item {
            label: label.into(),
            color: None,
            icon: None,
            entry: Entry::Submenu(menu),
        })
    }

    fn height(&self) -> Pixels {
        match self {
            Self::Item(_) => scaled_px(theme::ROW),
            Self::Separator => scaled_px(theme::SEPARATOR),
        }
    }
}

impl Browser {
    pub(super) fn open_tab_menu(
        &mut self,
        target: Target,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_tab_menu(cx);
        self.close_logins(cx);
        #[cfg(feature = "bookmarks")]
        self.close_bookmark_popup(window, cx);
        #[cfg(feature = "panels")]
        {
            self.hidden_panels_open = false;
        }
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        self.tab_menu = Some(TabMenu {
            target,
            anchor,
            focus,
            trail: Vec::new(),
        });
        cx.notify();
    }

    pub(super) fn close_tab_menu(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(menu) = self.tab_menu.take() else {
            return false;
        };
        if let Target::Page(target) = menu.target {
            self.engine
                .send(crate::engine::Command::DismissPageContextMenu {
                    tab: target.tab,
                    invocation: target.invocation,
                });
        }
        cx.notify();
        true
    }

    pub(super) fn render_tab_menu(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Deferred> {
        let popup = self.tab_menu.as_ref()?;
        let menu = self.entries_for_target(popup.target.clone(), cx)?;
        let viewport = window.viewport_size();
        let backdrop = div()
            .absolute()
            .inset_0()
            .occlude()
            .on_any_mouse_down(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.close_tab_menu(cx);
                this.focus_content(window, cx);
            }));
        let overlay = div()
            .id("context-menu-layer")
            .track_focus(&popup.focus)
            .absolute()
            .inset_0()
            .child(backdrop);
        Some(deferred(render_menu_chain(
            overlay, &menu, popup, viewport, cx,
        )))
    }

    fn highlight_menu_row(&mut self, depth: usize, index: Option<usize>, cx: &mut Context<Self>) {
        let Some(menu) = self.tab_menu.as_mut() else {
            return;
        };
        if menu.trail.get(depth).copied() == index {
            return;
        }
        menu.trail.truncate(depth);
        menu.trail.extend(index);
        cx.notify();
    }

    fn tab_menu_entries(&self, ids: &[TabId], cx: &App) -> Option<Menu> {
        let first = self.selection.first_menu_target(ids)?;
        let state = self.tabs.get(&first)?;
        let tools = tab_tools(!self.closed_tabs.is_empty(), state.muted);
        let rows = self.tab_menu_rows(ids, first, state, cx);
        #[cfg(feature = "containers")]
        let mut menu = self.build_tab_context_menu(TAB_LAYOUT, tools, rows);
        #[cfg(not(feature = "containers"))]
        let menu = self.build_tab_context_menu(TAB_LAYOUT, tools, rows);
        #[cfg(feature = "containers")]
        if let Some(header) = self.current_container_row(ids) {
            menu.rows.insert(0, header);
        }
        Some(menu)
    }

    fn tab_menu_rows(
        &self,
        ids: &[TabId],
        first: TabId,
        state: &super::TabState,
        cx: &App,
    ) -> Vec<NamedRow> {
        let pinned = self.tree.is_pinned(first);
        let local_pins = self.prefs.borrow().str("tabs.pinned_position") == "panel";
        let panel_move = self.tree.panel(first).filter(|_| !pinned || local_pins);
        let can_sort_tree = ids.len() > 1 || ids.iter().any(|&id| self.tree.is_parent(id));
        let mut rows = vec![
            (
                "move",
                self.move_submenu(panel_move, self.other_windows_available(cx)),
            ),
            (
                "color",
                color_submenu((ids.len() == 1).then_some(state.color)),
            ),
            ("sort_all", sorting::combined_sort_submenu(can_sort_tree)),
            ("sort", sort_submenu("Sort", true, false)),
            ("sort_tree", sort_submenu("Sort tree", can_sort_tree, true)),
            (
                "close",
                Row::conditional("Close", self.tabs.len() > 1, Action::Close),
            ),
        ];
        rows.push(("reopen", self.reopen_submenu(ids, cx)));
        rows.extend(self.site_menu_rows(
            #[cfg(feature = "containers")]
            ids,
            #[cfg(feature = "panels")]
            first,
            #[cfg(feature = "panels")]
            &state.url,
            cx,
        ));
        let can_edit_title = !pinned || self.pinned_titles_visible();
        rows.extend(tab_operations(
            pinned,
            ids.len(),
            self.can_unload(ids),
            can_edit_title,
        ));
        let all_kept = ids
            .iter()
            .all(|id| self.tabs.get(id).is_some_and(|tab| tab.keep_loaded));
        let label = if all_kept {
            "Allow unloading"
        } else {
            "Keep loaded"
        };
        rows.push((
            "keep_loaded",
            Row::action(label, Action::KeepLoaded(!all_kept)),
        ));
        if let Some(osso) = self.offered_engine(ids) {
            rows.push(("reopen_engine", reopen_engine_row(osso)));
        }
        rows.extend(self.optional_tab_rows(ids, pinned));
        rows
    }

    fn site_menu_rows(
        &self,
        #[cfg(feature = "containers")] ids: &[TabId],
        #[cfg(feature = "panels")] first: TabId,
        #[cfg(feature = "panels")] url: &str,
        cx: &App,
    ) -> Vec<NamedRow> {
        let mut rows = Vec::new();
        #[cfg(feature = "panels")]
        {
            let site = url.starts_with("https://") || url.starts_with("http://");
            rows.push((
                "site_settings",
                Row::conditional("Site settings", site, Action::ConfigureSite(first)),
            ));
        }
        if !self.private {
            #[cfg(feature = "containers")]
            rows.push(("open_copy", self.open_copy_submenu(ids)));
            rows.extend([(
                "copy_in_window",
                Row::conditional(
                    "Open copy in window",
                    self.other_windows_available(cx),
                    Action::CopyInWindow,
                ),
            )]);
        }
        rows
    }

    fn reopen_submenu(
        &self,
        #[cfg(feature = "containers")] ids: &[TabId],
        #[cfg(not(feature = "containers"))] _ids: &[TabId],
        cx: &App,
    ) -> Row {
        let (new, existing) = if self.private {
            ("New normal window", "Reopen in normal window")
        } else {
            ("New private window", "Reopen in private window")
        };
        let rows = vec![
            Row::action(new, Action::ReopenInNewWindow),
            Row::conditional(
                existing,
                self.opposite_window_available(cx),
                Action::ReopenInWindow,
            ),
        ];
        #[cfg(feature = "containers")]
        let mut rows = rows;
        #[cfg(feature = "containers")]
        let mut web_tabs = ids
            .iter()
            .filter_map(|id| self.tabs.get(id))
            .filter(|tab| !super::is_internal_url(&tab.url))
            .peekable();
        #[cfg(feature = "containers")]
        if !self.private && web_tabs.peek().is_some() {
            if web_tabs.all(|tab| self.containers.assigned(&tab.url).is_some()) {
                return Row::run("Reopen in", None);
            }
            rows.push(Row::Separator);
            rows.extend(self.container_destinations(ids, Action::SetContainer));
            rows.push(Row::action("New container…", Action::ReopenInNewContainer));
        }
        Row::submenu("Reopen in", rows)
    }

    #[cfg(feature = "containers")]
    fn open_copy_submenu(&self, ids: &[TabId]) -> Row {
        Row::submenu(
            "Open copy in container",
            self.container_destinations(ids, Action::CopyInContainer),
        )
    }

    #[cfg(feature = "containers")]
    pub(super) fn menu_containers(&self) -> impl Iterator<Item = &Container> {
        let ignore = parse_container_rules(self.prefs.borrow().str(IGNORE_CONTAINERS))
            .expect("container ignore preference is validated");
        self.ordered_containers()
            .into_iter()
            .filter(move |container| !ignore.iter().any(|rule| rule.matches(&container.name)))
    }

    #[cfg(feature = "panels")]
    pub(super) fn open_new_tab_menu(
        &mut self,
        panel: PanelId,
        origin: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_tab_menu(Target::NewTab(panel), origin, window, cx);
    }

    #[cfg(feature = "panels")]
    fn new_tab_menu_entries(&self, _panel: PanelId) -> Menu {
        #[cfg(feature = "containers")]
        let mut rows = container_choices(self.ordered_containers(), Action::NewInContainer);
        #[cfg(all(not(feature = "containers"), feature = "panels"))]
        let mut rows = Vec::new();
        #[cfg(feature = "containers")]
        rows.extend([
            Row::action("New container", Action::CreateContainer),
            Row::Separator,
        ]);
        #[cfg(feature = "panels")]
        rows.push(Row::action("Manage shortcuts", Action::ManageShortcuts));
        #[cfg(feature = "containers")]
        rows.push(Row::action("Manage containers", Action::ManageContainers));
        Menu {
            tools: Vec::new(),
            rows,
        }
    }

    #[cfg(feature = "panels")]
    fn run_new_tab_action(
        &mut self,
        panel: PanelId,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            #[cfg(feature = "containers")]
            Action::NewInContainer(container) => {
                self.open_explicit_container_tab(panel, container, window, cx)
            }
            #[cfg(feature = "containers")]
            Action::CreateContainer => self.edit_container(None, Some(panel), window, cx),
            #[cfg(feature = "containers")]
            Action::ManageContainers => self.show_container_list(window, cx),
            #[cfg(feature = "panels")]
            Action::ManageShortcuts => self.edit_panel_popup(panel, window, cx),
            _ => unreachable!("not a new-tab menu action"),
        }
    }

    #[cfg(feature = "panels")]
    fn auxiliary_menu_entries(&self) -> Menu {
        Menu {
            tools: Vec::new(),
            rows: vec![
                Row::action("Panel settings", Action::EditAuxiliary),
                Row::action("Unload panel type", Action::Unload),
                Row::action("Hide panel", Action::HideAuxiliary),
                Row::action("Remove panel", Action::RemoveAuxiliary),
            ],
        }
    }

    #[cfg(feature = "panels")]
    fn add_panel_menu_entries(&self) -> Menu {
        use crate::panel_layout::AuxiliaryPanelKind;
        Menu {
            tools: Vec::new(),
            rows: vec![
                Row::action("New tab panel", Action::NewPanel),
                #[cfg(feature = "bookmarks")]
                Row::action(
                    "New bookmarks panel",
                    Action::CreateAuxiliary(AuxiliaryPanelKind::Bookmarks),
                ),
                #[cfg(feature = "history")]
                Row::action(
                    "New history panel",
                    Action::CreateAuxiliary(AuxiliaryPanelKind::History),
                ),
            ],
        }
    }

    #[cfg(feature = "panels")]
    fn run_auxiliary_action(
        &mut self,
        id: PanelId,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            Action::EditAuxiliary => self.edit_auxiliary_panel_popup(id, window, cx),
            Action::Unload => {
                self.active_auxiliary = None;
                self.show_sidebar_view(super::SidebarView::Tabs, window, cx);
            }
            Action::RemoveAuxiliary => self.remove_auxiliary_panel(id, window, cx),
            Action::HideAuxiliary => {
                self.set_auxiliary_panel_hidden(id, true, cx);
                if self.active_auxiliary == Some(id) {
                    self.active_auxiliary = None;
                    self.show_sidebar_view(super::SidebarView::Tabs, window, cx);
                }
            }
            _ => unreachable!("not an auxiliary panel action"),
        }
    }

    fn run_menu_action(&mut self, action: Action, window: &mut Window, cx: &mut Context<Self>) {
        let Some(menu) = self.tab_menu.take() else {
            return;
        };
        match menu.target {
            Target::Page(target) => self.activate_page_menu_item(target, action, window, cx),
            Target::OssoPage(tab) => self.activate_osso_page_menu_item(tab, action, window, cx),
            Target::Tab(tab) => {
                let ids = self.selection.menu_targets(&self.tree, tab);
                self.finish_search_menu_action(super::SidebarView::Tabs, window, cx);
                self.apply_tab_action(action, &ids, window, cx);
            }
            #[cfg(feature = "panels")]
            Target::Panel(panel) => self.run_panel_action(panel, action, window, cx),
            #[cfg(feature = "panels")]
            Target::NewTab(panel) => self.run_new_tab_action(panel, action, window, cx),
            #[cfg(feature = "panels")]
            Target::Auxiliary(panel) => self.run_auxiliary_action(panel, action, window, cx),
            #[cfg(feature = "panels")]
            Target::AddPanel => match action {
                Action::NewPanel => self.create_panel_popup(Vec::new(), window, cx),
                Action::CreateAuxiliary(kind) => {
                    self.create_auxiliary_panel_popup(kind, window, cx)
                }
                _ => unreachable!("not a create panel action"),
            },
        }
        cx.notify();
    }
}

fn render_menu_chain(
    mut overlay: Stateful<Div>,
    mut current: &Menu,
    popup: &TabMenu,
    viewport: Size<Pixels>,
    cx: &mut Context<Browser>,
) -> Stateful<Div> {
    let mut position = popup.anchor;
    for depth in 0..=popup.trail.len() {
        position = current.clamp(position, viewport);
        let selected = popup.trail.get(depth).copied();
        overlay = overlay.child(current.render(position, viewport, depth, selected, cx));
        let Some((child, y)) = selected.and_then(|idx| current.submenu_at(idx)) else {
            break;
        };
        position = submenu_position(position, y, viewport.width);
        current = child;
    }
    overlay
}

fn tab_tools(can_undo: bool, muted: bool) -> Vec<NamedTool> {
    let mute_label = if muted { "Unmute" } else { "Mute" };
    let mute_icon = if muted {
        style::icon::LOUD
    } else {
        style::icon::MUTE
    };
    vec![
        ("undo", Tool::undo(can_undo)),
        (
            "mute",
            Tool {
                label: mute_label,
                icon: Cow::Borrowed(mute_icon),
                action: Some(Action::Mute(!muted)),
            },
        ),
        (
            "reload",
            Tool {
                label: "Reload",
                icon: Cow::Borrowed(style::icon::RELOAD),
                action: Some(Action::Reload),
            },
        ),
        #[cfg(feature = "bookmarks")]
        (
            "bookmark",
            Tool {
                label: "Add to bookmarks",
                icon: Cow::Owned(bookmark_star_svg(false)),
                action: Some(Action::Bookmark),
            },
        ),
    ]
}

fn reopen_engine_row(osso: bool) -> Row {
    let engine = if osso { "Osso engine" } else { "WebKit" };
    Row::action(
        format!("Reopen with {engine}"),
        Action::ReopenWithEngine { osso },
    )
}

fn tab_operations(
    pinned: bool,
    count: usize,
    can_unload: bool,
    can_edit_title: bool,
) -> Vec<NamedRow> {
    let pin_label = if pinned { "Unpin" } else { "Pin" };
    let urls = if count == 1 { "Copy URL" } else { "Copy URLs" };
    let titles = if count == 1 {
        "Copy title"
    } else {
        "Copy titles"
    };
    vec![
        ("pin", Row::action(pin_label, Action::Pin(!pinned))),
        ("duplicate", Row::action("Duplicate", Action::Duplicate)),
        (
            "unload",
            Row::conditional("Unload", can_unload, Action::Unload),
        ),
        ("copy_urls", Row::action(urls, Action::Copy(CopyField::Url))),
        (
            "copy_titles",
            Row::action(titles, Action::Copy(CopyField::Title)),
        ),
        (
            "edit_title",
            Row::conditional("Edit title", can_edit_title, Action::EditTitle),
        ),
    ]
}

impl Browser {
    fn move_submenu(&self, current: Option<PanelId>, has_other_window: bool) -> Row {
        let rows = vec![
            Row::action("New window", Action::MoveToNewWindow),
            Row::conditional("Window…", has_other_window, Action::ChooseWindow),
        ];
        #[cfg(feature = "panels")]
        let mut rows = rows;
        #[cfg(feature = "panels")]
        if let Some(current) = current {
            rows.push(Row::Separator);
            rows.extend(self.panel_move_rows(current));
            rows.push(Row::action("New panel", Action::MoveToNewPanel));
        }
        #[cfg(not(feature = "panels"))]
        {
            let _ = current;
        }
        Row::submenu("Move to", rows)
    }

    #[cfg(feature = "panels")]
    fn panel_move_rows(&self, current: PanelId) -> impl Iterator<Item = Row> + '_ {
        self.panel_ids()
            .into_iter()
            .filter(move |&panel| panel != current)
            .map(|panel| Row::action(self.panel(panel).name.clone(), Action::Move(panel)))
    }
}

#[cfg(feature = "containers")]
fn container_choices<'a>(
    containers: impl IntoIterator<Item = &'a Container>,
    action: fn(Option<ContainerId>) -> Action,
) -> Vec<Row> {
    let default = Row::action("No container", action(None));
    let named = containers
        .into_iter()
        .map(|entry| Row::action(entry.name.clone(), action(Some(entry.id.clone()))));
    std::iter::once(default).chain(named).collect()
}

fn color_submenu(used: Option<Option<u32>>) -> Row {
    let colors = theme::TAB_COLORS
        .iter()
        .copied()
        .filter(|(_, color)| Some(*color) != used);
    let rows = colors
        .map(|(label, color)| {
            Row::Item(Item {
                label: label.into(),
                color,
                icon: None,
                entry: Entry::Run(Some(Action::Color(color))),
            })
        })
        .collect();
    Row::submenu("Set color", rows)
}

fn submenu_position(parent: Point<Pixels>, offset: Pixels, width: Pixels) -> Point<Pixels> {
    let menu_width = scaled_px(theme::WIDTH);
    let right = parent.x + menu_width;
    let x = if right + menu_width <= width {
        right
    } else {
        parent.x - menu_width
    };
    point(x, parent.y + offset)
}

impl Menu {
    fn inset(&self) -> Pixels {
        let header = if self.tools.is_empty() {
            0.
        } else {
            theme::TOOLS + theme::SEPARATOR
        };
        scaled_px(theme::OUTER + 1. + header)
    }

    fn clamp(&self, position: Point<Pixels>, viewport: Size<Pixels>) -> Point<Pixels> {
        let rows: Pixels = self.rows.iter().map(Row::height).sum();
        let height = self.inset() + rows + scaled_px(theme::OUTER + 1.);
        let x = position
            .x
            .min(viewport.width - scaled_px(theme::WIDTH))
            .max(px(0.));
        let y = position.y.min(viewport.height - height).max(px(0.));
        point(x, y)
    }

    fn submenu_at(&self, index: usize) -> Option<(&Self, Pixels)> {
        let Row::Item(Item {
            entry: Entry::Submenu(menu),
            ..
        }) = self.rows.get(index)?
        else {
            return None;
        };
        let previous: Pixels = self.rows[..index].iter().map(Row::height).sum();
        Some((menu, self.inset() + previous))
    }

    fn render(
        &self,
        position: Point<Pixels>,
        viewport: Size<Pixels>,
        depth: usize,
        selected: Option<usize>,
        cx: &mut Context<Browser>,
    ) -> impl IntoElement {
        v_flex()
            .id(("tab-menu", depth))
            .absolute()
            .top(position.y)
            .left(position.x)
            .w(scaled_px(theme::WIDTH))
            .max_w_full()
            .max_h(viewport.height)
            .overflow_y_scroll()
            .plate(&Palette::of(cx))
            .text_color(style::frame_fg())
            .text_size(theme::font())
            .rounded(scaled_px(theme::POPUP_RADIUS))
            .p(scaled_px(theme::OUTER))
            .occlude()
            .when(!self.tools.is_empty(), |menu| {
                menu.child(self.render_tools(cx)).child(separator())
            })
            .children(
                self.rows
                    .iter()
                    .enumerate()
                    .map(|(index, row)| render_row(row, depth, index, selected == Some(index), cx)),
            )
    }

    fn render_tools(&self, cx: &mut Context<Browser>) -> impl IntoElement {
        h_flex().h(scaled_px(theme::TOOLS)).children(
            self.tools
                .iter()
                .enumerate()
                .map(|(index, tool)| tool.render(index, cx)),
        )
    }
}

impl Tool {
    fn undo(enabled: bool) -> Self {
        Self {
            label: "Undo close tab",
            icon: Cow::Borrowed(style::icon::TOOLBAR_BACK),
            action: enabled.then_some(Action::Undo),
        }
    }

    fn render(&self, index: usize, cx: &mut Context<Browser>) -> Button {
        let action = self.action.clone();
        Button::new(("tab-tool", index))
            .ghost()
            .small()
            .flex_1()
            .h_full()
            .disabled(action.is_none())
            .tooltip(self.label)
            .accessibility_label(self.label)
            .child(
                svg()
                    .data(self.icon.as_ref())
                    .size(scaled_px(theme::ICON))
                    .text_color(style::frame_fg()),
            )
            .when_some(action, |button, action| {
                button.on_click(cx.listener(move |this, _, window, cx| {
                    this.run_menu_action(action.clone(), window, cx)
                }))
            })
    }
}

fn separator() -> Div {
    div()
        .flex_none()
        .mx(scaled_px(theme::INNER))
        .my(scaled_px(theme::OUTER))
        .h(scaled_px(1.))
        .bg(style::hover_overlay())
}

fn render_row(
    row: &Row,
    depth: usize,
    index: usize,
    selected: bool,
    cx: &mut Context<Browser>,
) -> AnyElement {
    let Row::Item(item) = row else {
        return separator().into_any_element();
    };
    #[cfg(feature = "containers")]
    let selectable = !matches!(item.entry, Entry::Run(None) | Entry::Info);
    #[cfg(not(feature = "containers"))]
    let selectable = !matches!(item.entry, Entry::Run(None));
    h_flex()
        .id(("tab-menu-item", index))
        .role(Role::MenuItem)
        .aria_label(item.label.clone())
        .aria_disabled(!selectable)
        .flex_none()
        .h(scaled_px(theme::ROW))
        .px(scaled_px(theme::INNER * 2.))
        .rounded(scaled_px(theme::ROW_RADIUS))
        .gap(scaled_px(theme::INNER * 2.))
        .when_some(item.icon, |row, (icon, color)| {
            row.child(super::sidebar::icon_svg(icon.asset(), theme::ICON, color).flex_none())
        })
        .child(item.label.clone())
        .when(selectable, |row| row.hover(|row| row.bg(theme::hover())))
        .when(selected, |row| row.bg(theme::hover()))
        .when_some(item.color, |row, color| {
            row.child(div().size(scaled_px(8.)).rounded_full().bg(rgb(color)))
        })
        .on_mouse_move(cx.listener(move |this, _, _, cx| {
            this.highlight_menu_row(depth, selectable.then_some(index), cx)
        }))
        .map(|row| register_menu_item(row, &item.entry, depth, index, cx))
        .into_any_element()
}

fn register_menu_item(
    row: Stateful<Div>,
    entry: &Entry,
    depth: usize,
    index: usize,
    cx: &mut Context<Browser>,
) -> Stateful<Div> {
    match entry {
        #[cfg(feature = "containers")]
        Entry::Info => row,
        Entry::Submenu(_) => row.child(div().flex_1()).child("›").on_click(
            cx.listener(move |this, _, _, cx| this.highlight_menu_row(depth, Some(index), cx)),
        ),
        Entry::Run(None) => row.opacity(theme::DISABLED),
        Entry::Run(Some(action)) => {
            let action = action.clone();
            row.on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                this.run_menu_action(action.for_menu_click(event.modifiers()), window, cx)
            }))
        }
    }
}

#[cfg(test)]
mod tests {
    #[cfg(feature = "bookmarks")]
    use super::SortKey;
    #[cfg(feature = "containers")]
    use super::container_choices;
    use super::{
        Action, CopyField, Entry, Item, Menu, Row, color_submenu, submenu_position, tab_operations,
        tab_tools,
    };
    #[cfg(feature = "containers")]
    use crate::containers::Containers;
    #[cfg(feature = "bookmarks")]
    use gpui_kit::Modifiers;
    use gpui_kit::{point, px, size};

    /// The label and whether the row runs an action, for a runnable row.
    fn runnable(row: &Row) -> Option<(String, bool)> {
        match row {
            Row::Item(Item {
                label,
                entry: Entry::Run(action),
                ..
            }) => Some((label.to_string(), action.is_some())),
            _ => None,
        }
    }

    fn submenu_rows(row: Row) -> Vec<Row> {
        match row {
            Row::Item(Item {
                entry: Entry::Submenu(menu),
                ..
            }) => menu.rows,
            _ => panic!("expected a submenu"),
        }
    }

    #[cfg(feature = "bookmarks")]
    #[test]
    fn alt_click_switches_sort_scope_editor_placement_and_bookmark_destination() {
        let alt = Modifiers {
            alt: true,
            ..Modifiers::default()
        };
        let plain = Modifiers::default();
        let click = |action: Action, modifiers| action.for_menu_click(modifiers);
        assert!(matches!(
            click(Action::Sort(SortKey::Url, true), alt),
            Action::SortTree(SortKey::Url, true)
        ));
        assert!(matches!(
            click(Action::Sort(SortKey::Url, true), plain),
            Action::Sort(SortKey::Url, true)
        ));
        assert!(matches!(
            click(Action::EditPanel(4), alt),
            Action::EditPanelInSidebar(4)
        ));
        assert!(matches!(
            click(Action::EditPanelInSidebar(4), alt),
            Action::EditPanel(4)
        ));
        assert!(matches!(
            click(Action::SavePanelBookmarks(4, false), alt),
            Action::SavePanelBookmarksAt(4)
        ));
        // Re-saving a linked panel keeps its folder.
        assert!(matches!(
            click(Action::SavePanelBookmarks(4, true), alt),
            Action::SavePanelBookmarks(4, true)
        ));
        // A plain click runs each action unchanged.
        assert!(matches!(
            click(Action::EditPanel(4), plain),
            Action::EditPanel(4)
        ));
        assert!(matches!(
            click(Action::EditPanelInSidebar(4), plain),
            Action::EditPanelInSidebar(4)
        ));
        assert!(matches!(
            click(Action::SavePanelBookmarks(4, false), plain),
            Action::SavePanelBookmarks(4, false)
        ));
    }

    #[test]
    fn tab_operations_name_plural_copies_and_disable_unavailable_rows() {
        let rows = |pinned, count, unload, edit| {
            tab_operations(pinned, count, unload, edit)
                .iter()
                .map(|(key, row)| (*key, runnable(row).unwrap()))
                .collect::<Vec<_>>()
        };
        let single = rows(true, 1, false, false);
        assert_eq!(single[0], ("pin", ("Unpin".into(), true)));
        assert_eq!(single[2], ("unload", ("Unload".into(), false)));
        assert_eq!(single[3].1.0, "Copy URL");
        assert_eq!(single[4].1.0, "Copy title");
        assert_eq!(single[5], ("edit_title", ("Edit title".into(), false)));
        let many = rows(false, 3, true, true);
        assert_eq!(many[0].1.0, "Pin");
        assert!(many[2].1.1 && many[5].1.1);
        assert_eq!(
            (many[3].1.0.as_str(), many[4].1.0.as_str()),
            ("Copy URLs", "Copy titles")
        );
        assert!(matches!(
            tab_operations(false, 3, true, true)[4].1,
            Row::Item(Item {
                entry: Entry::Run(Some(Action::Copy(CopyField::Title))),
                ..
            })
        ));
    }

    #[test]
    fn color_menu_omits_only_the_shared_current_color() {
        let labels = |used| {
            submenu_rows(color_submenu(used))
                .iter()
                .map(|row| runnable(row).unwrap().0)
                .collect::<Vec<_>>()
        };
        assert_eq!(labels(None).len(), 9);
        assert!(!labels(Some(None)).contains(&"Default".to_owned()));
        let without_blue = labels(Some(Some(0x37adff)));
        assert_eq!(without_blue.len(), 8);
        assert!(without_blue.contains(&"Default".to_owned()));
        assert!(!without_blue.contains(&"Blue".to_owned()));
    }

    #[cfg(feature = "containers")]
    #[test]
    fn container_choices_start_with_no_container() {
        let config = Containers::parse(
            "[[container]]\nid = \"work\"\nname = \"Work\"\ncolor = \"blue\"\nicon = \"briefcase\"\n",
        )
        .unwrap();
        let rows = container_choices(config.entries(), Action::SetContainer);
        let labels: Vec<_> = rows.iter().map(|row| runnable(row).unwrap().0).collect();
        assert_eq!(labels, ["No container", "Work"]);
        assert!(matches!(
            &rows[0],
            Row::Item(Item {
                entry: Entry::Run(Some(Action::SetContainer(None))),
                ..
            })
        ));
    }

    #[test]
    fn submenus_open_right_when_they_fit_exactly_and_align_with_their_row() {
        assert_eq!(
            submenu_position(point(px(0.), px(5.)), px(7.), px(384.)),
            point(px(192.), px(12.))
        );
        let menu = Menu {
            tools: Vec::new(),
            rows: vec![
                Row::action("Reload", Action::Reload),
                Row::Separator,
                Row::submenu(
                    "Move to",
                    vec![Row::action("New window", Action::MoveToNewWindow)],
                ),
            ],
        };
        assert!(menu.submenu_at(0).is_none());
        assert!(menu.submenu_at(9).is_none());
        let (submenu, offset) = menu.submenu_at(2).unwrap();
        assert_eq!(submenu.rows.len(), 1);
        // Outer padding and border (3) plus one row (26) and one separator (5).
        assert_eq!(offset, px(34.));
    }

    #[test]
    fn tab_menu_stays_inside_the_window_at_bottom_right() {
        let menu = Menu {
            tools: tab_tools(true, false)
                .into_iter()
                .map(|(_, tool)| tool)
                .collect(),
            rows: vec![Row::action("Unload", Action::Unload), Row::Separator],
        };
        let viewport = size(px(320.), px(150.));
        let position = menu.clamp(point(px(319.), px(149.)), viewport);
        assert_eq!(position, point(px(128.), px(78.)));
        let next = submenu_position(position, px(10.), viewport.width);
        assert_eq!(menu.clamp(next, viewport), point(px(0.), px(78.)));
    }
}
