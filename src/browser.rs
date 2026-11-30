//! The browser window: Sidebery-style sidebar (panels, pinned tabs, tab
//! tree), URL bar, search bar, settings panel and the page.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc::UnboundedReceiver;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Selectable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

mod config_page;
mod history_panel;
mod sidebar;
mod style;
mod toolbar;

use crate::engine::{Command, Engine, Event, TabId};
use crate::page::Page;
use crate::settings::{SEARCH_ENGINES, Settings};
use crate::tabs::{self, PanelId, Placement, Row, TabTree, Zone};
use sidebar::{DropMarker, PANELS};

actions!(browser, [NewTab, ToggleSearch, HideOverlays]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-t", NewTab, None),
        KeyBinding::new("ctrl-f", ToggleSearch, None),
        KeyBinding::new("escape", HideOverlays, None),
    ]);
}

/// One network session per panel.
pub fn container_count() -> usize {
    PANELS.len()
}

/// How long a dragged tab hovers over another before that one activates
/// (Sidebery `dndTabActDelay`).
const DRAG_ACTIVATE_DELAY: Duration = Duration::from_millis(750);

/// What the sidebar shows for each tab, from the engine's events.
#[derive(Default)]
struct TabState {
    title: SharedString,
    url: String,
    loading: bool,
    playing: bool,
    muted: bool,
    favicon: Option<Arc<Image>>,
}

pub struct Browser {
    engine: Rc<Engine>,
    page: Entity<Page>,
    tree: TabTree,
    tabs: HashMap<TabId, TabState>,
    active: TabId,
    active_panel: PanelId,
    /// Each panel's last active tab, restored when switching to the panel.
    panel_tabs: HashMap<PanelId, TabId>,
    hidden_panels_open: bool,
    /// Where the dragged tab would land, while a drag is over the sidebar.
    drop_marker: Option<DropMarker>,
    /// The tab a drag hovers inside; it activates after a delay.
    hover_target: Option<TabId>,
    /// Pointer x of the last press in the sidebar: a drag starts there.
    press_x: Pixels,
    wheel_switched: Instant,
    settings: Settings,
    search_visible: bool,
    settings_visible: bool,
    /// Keyboard focus while the settings panel is open, so Escape closes it.
    settings_focus: FocusHandle,
    url_input: Entity<InputState>,
    search_input: Entity<InputState>,
    engine_error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl Browser {
    pub fn new(
        engine: Engine,
        events: UnboundedReceiver<Event>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let engine = Rc::new(engine);
        let page = cx.new(|cx| Page::new(engine.clone(), window, cx));
        let url_input = cx.new(|cx| InputState::new(window, cx).placeholder("Enter URL..."));
        let search_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("Type to search (prefix: g=Google, y=YouTube, a=Amazon...)")
        });
        let subscriptions = vec![
            cx.subscribe_in(
                &url_input,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.navigate(window, cx);
                    }
                },
            ),
            cx.subscribe_in(
                &search_input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } => this.execute_search(window, cx),
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            ),
        ];
        cx.spawn_in(window, async move |this, cx| {
            receive_events(this, events, cx).await
        })
        .detach();

        let mut browser = Self {
            engine,
            page,
            tree: TabTree::new(),
            tabs: HashMap::new(),
            active: 0,
            active_panel: 0,
            panel_tabs: HashMap::new(),
            hidden_panels_open: false,
            drop_marker: None,
            hover_target: None,
            press_x: px(0.),
            wheel_switched: Instant::now(),
            settings: Settings::default(),
            search_visible: false,
            settings_visible: false,
            settings_focus: cx.focus_handle(),
            url_input,
            search_input,
            engine_error: None,
            _subscriptions: subscriptions,
        };
        browser.open_tab(0, Placement::PanelStart, None, window, cx);
        browser
    }

    fn handle_events(&mut self, events: Vec<Event>, window: &mut Window, cx: &mut Context<Self>) {
        for event in events {
            self.handle_event(event, window, cx);
        }
        cx.notify();
    }

    fn handle_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::Title { tab, title } => self.update_tab(tab, |t| t.title = title.into()),
            Event::Uri { tab, uri } => self.update_uri(tab, uri, window, cx),
            Event::Loading { tab, loading } => self.update_tab(tab, |t| t.loading = loading),
            Event::Audio {
                tab,
                playing,
                muted,
            } => self.update_tab(tab, |t| {
                t.playing = playing;
                t.muted = muted;
            }),
            Event::Favicon { tab, png } => self.update_tab(tab, |t| {
                t.favicon =
                    png.map(|png| Arc::new(Image::from_bytes(ImageFormat::Png, png.to_vec())))
            }),
            Event::Opened {
                tab,
                opener,
                background,
            } => self.adopt_tab(tab, opener, background, window, cx),
            Event::CloseRequested(tab) => self.close_tab(tab, window, cx),
            Event::Navigation { .. } => {
                // toolbar: back and forward availability
            }
            Event::Cursor { tab, cursor } => {
                self.page
                    .update(cx, |page, cx| page.set_cursor(tab, cursor, cx));
            }
            Event::Closed(tab) => {
                self.page.update(cx, |page, _| page.forget_tab(tab, window));
            }
            Event::Failed(message) => self.engine_error = Some(message),
        }
    }

    fn update_tab(&mut self, tab: TabId, update: impl FnOnce(&mut TabState)) {
        if let Some(state) = self.tabs.get_mut(&tab) {
            update(state);
        }
    }

    fn update_uri(&mut self, tab: TabId, uri: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(state) = self.tabs.get_mut(&tab) else {
            return;
        };
        state.url = uri.clone();
        if tab == self.active {
            self.url_input
                .update(cx, |input, cx| input.set_value(uri, window, cx));
        }
        cx.notify();
    }

    /// Creates the tab's page surface and records it in the tree.
    fn add_tab(
        &mut self,
        id: TabId,
        panel: PanelId,
        placement: Placement,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<crate::presenter::WaylandObject> {
        let surface = match self.page.update(cx, |page, _| page.add_tab(id, window)) {
            Ok(surface) => surface,
            Err(error) => {
                self.engine_error = Some(format!("tab surface: {error:#}"));
                cx.notify();
                return None;
            }
        };
        self.tree.insert(id, panel, placement);
        self.tabs.insert(
            id,
            TabState {
                title: "New Tab".into(),
                ..TabState::default()
            },
        );
        Some(surface)
    }

    fn open_tab(
        &mut self,
        panel: PanelId,
        placement: Placement,
        url: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let id = self.engine.allocate_tab_id();
        let Some(surface) = self.add_tab(id, panel, placement, window, cx) else {
            return;
        };
        self.engine.send(Command::Open {
            tab: id,
            container: panel,
            surface,
        });
        self.select_tab(id, window, cx);
        match url {
            Some(url) => self.load(url, window, cx),
            None => self
                .url_input
                .update(cx, |input, cx| input.focus(window, cx)),
        }
    }

    /// A tab the page opened (link in a new tab, `window.open`): it goes
    /// after the opener's branch, at the opener's level (Sidebery
    /// `moveNewTabParent = sibling`).
    fn adopt_tab(
        &mut self,
        id: TabId,
        opener: TabId,
        background: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let panel = self.tree.panel(opener).unwrap_or(self.active_panel);
        let placement = Placement::AfterOpenerBranch(opener);
        let Some(surface) = self.add_tab(id, panel, placement, window, cx) else {
            return;
        };
        self.engine.send(Command::Attach { tab: id, surface });
        if !background {
            self.select_tab(id, window, cx);
        }
    }

    fn new_tab(&mut self, _: &NewTab, window: &mut Window, cx: &mut Context<Self>) {
        self.open_tab(self.active_panel, Placement::PanelStart, None, window, cx);
    }

    /// Middle-click on the new-tab button: a child of the active tab
    /// (Sidebery `newTabMiddleClickAction = new_child`).
    fn new_child_tab(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let placement = match self.tree.panel(self.active) {
            Some(panel) if panel == self.active_panel && !self.tree.is_pinned(self.active) => {
                Placement::LastChildOf(self.active)
            }
            _ => Placement::PanelStart,
        };
        self.open_tab(self.active_panel, placement, None, window, cx);
    }

    /// Closes a tab, and its branch when folded. The last tab stays open.
    fn close_tab(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let close_branch = true;
        let doomed = if close_branch && self.tree.is_folded(id) {
            self.tree.branch(id)
        } else {
            vec![id]
        };
        if doomed.len() >= self.tabs.len() {
            return;
        }
        let next = self.tree.next_active_after_close(id, close_branch);
        for tab in self.tree.remove(id, close_branch) {
            self.tabs.remove(&tab);
            self.engine.send(Command::Close(tab));
            self.page.update(cx, |page, _| page.remove_tab(tab));
        }
        if !self.tabs.contains_key(&self.active) {
            let next = next.or_else(|| self.tabs.keys().copied().min());
            if let Some(next) = next {
                self.select_tab(next, window, cx);
            }
        }
        cx.notify();
    }

    fn select_tab(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.active = id;
        if !self.tree.is_pinned(id)
            && let Some(panel) = self.tree.panel(id)
        {
            self.active_panel = panel;
            self.panel_tabs.insert(panel, id);
        }
        let url = self
            .tabs
            .get(&id)
            .map(|t| t.url.clone())
            .unwrap_or_default();
        self.url_input
            .update(cx, |input, cx| input.set_value(url, window, cx));
        self.page.update(cx, |page, cx| page.set_active(id, cx));
        cx.notify();
    }

    /// Shows a panel and activates its last active tab (Sidebery
    /// `activateLastTabOnPanelSwitching`).
    fn select_panel(&mut self, panel: PanelId, window: &mut Window, cx: &mut Context<Self>) {
        self.active_panel = panel;
        let last = self
            .panel_tabs
            .get(&panel)
            .copied()
            .filter(|tab| self.tree.panel(*tab) == Some(panel) && !self.tree.is_pinned(*tab))
            .or_else(|| self.tree.rows(panel).first().map(|row| row.id));
        if let Some(tab) = last {
            self.select_tab(tab, window, cx);
        }
        cx.notify();
    }

    fn toggle_fold(&mut self, id: TabId, cx: &mut Context<Self>) {
        self.tree.toggle_fold(id);
        cx.notify();
    }

    fn toggle_mute(&mut self, id: TabId, cx: &mut Context<Self>) {
        let Some(state) = self.tabs.get_mut(&id) else {
            return;
        };
        state.muted = !state.muted;
        self.engine.send(Command::SetMuted {
            tab: id,
            muted: state.muted,
        });
        cx.notify();
    }

    /// Moves a tab's branch to the end of another panel; its pages reload
    /// in that panel's session.
    fn move_tab_to_panel(
        &mut self,
        id: TabId,
        panel: PanelId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.drop_marker = None;
        let from = self.tree.panel(id);
        self.tree.move_to_panel_end(id, panel);
        self.reopen_moved(id, from, window, cx);
    }

    /// Reloads a moved branch in its new panel's session.
    fn reopen_moved(
        &mut self,
        id: TabId,
        from: Option<PanelId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let to = self.tree.panel(id);
        if to != from
            && let Some(panel) = to
        {
            for tab in self.tree.branch(id) {
                self.engine.send(Command::Reopen {
                    tab,
                    container: panel,
                });
            }
        }
        if self.tree.branch(id).contains(&self.active) {
            self.select_tab(self.active, window, cx);
        }
        cx.notify();
    }

    /// Drops a dragged tab at the current marker.
    fn drop_tab(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        let marker = self.drop_marker.take();
        self.hover_target = None;
        let from = self.tree.panel(id);
        match marker {
            Some(DropMarker::Pinned) => self.tree.set_pinned(id, true),
            Some(_) => {
                let rows = self.tree.rows(self.active_panel);
                if let Some(drop) = self.marker_drop_for(marker, &rows) {
                    self.tree.move_branch(id, drop);
                }
            }
            None => {}
        }
        self.reopen_moved(id, from, window, cx);
    }

    fn set_drop_marker(&mut self, marker: Option<DropMarker>, cx: &mut Context<Self>) {
        if self.drop_marker != marker {
            self.drop_marker = marker;
            self.hover_target = None;
            cx.notify();
        }
    }

    /// Activates the tab a drag rests inside, after a delay (Sidebery
    /// `dndTabAct`).
    fn activate_after_hover(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.hover_target = Some(id);
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(DRAG_ACTIVATE_DELAY).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.hover_target == Some(id) && cx.has_active_drag() {
                    this.select_tab(id, window, cx);
                }
            });
        })
        .detach();
    }

    /// Where a drop at the current marker would put a tab.
    fn marker_drop(&self, rows: &[Row]) -> Option<tabs::Drop> {
        self.marker_drop_for(self.drop_marker, rows)
    }

    fn marker_drop_for(&self, marker: Option<DropMarker>, rows: &[Row]) -> Option<tabs::Drop> {
        match marker? {
            DropMarker::Row {
                row,
                zone,
                level_offset,
            } => Some(tabs::drop_target(rows, row, zone, level_offset)),
            DropMarker::End { level_offset } if !rows.is_empty() => Some(tabs::drop_target(
                rows,
                rows.len() - 1,
                Zone::After,
                level_offset,
            )),
            DropMarker::End { .. } => Some(tabs::Drop {
                panel: self.active_panel,
                parent: None,
                before: None,
            }),
            DropMarker::Pinned => None,
        }
    }

    fn load(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        self.engine.send(Command::Load {
            tab: self.active,
            url: url.clone(),
        });
        self.update_uri(self.active, url, window, cx);
        self.page.update(cx, |page, cx| page.focus(window, cx));
    }

    fn navigate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.url_input.read(cx).value();
        if text.trim().is_empty() {
            return;
        }
        let url = self.settings.address_url(&text);
        self.load(url, window, cx);
    }

    fn execute_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let query = self.search_input.read(cx).value();
        if query.trim().is_empty() {
            return;
        }
        let url = self.settings.search_url(&query);
        self.search_input
            .update(cx, |input, cx| input.set_value("", window, cx));
        self.search_visible = false;
        self.load(url, window, cx);
    }

    fn toggle_search(&mut self, _: &ToggleSearch, window: &mut Window, cx: &mut Context<Self>) {
        self.search_visible = !self.search_visible;
        if self.search_visible {
            self.settings_visible = false;
            self.search_input
                .update(cx, |input, cx| input.focus(window, cx));
        }
        cx.notify();
    }

    fn toggle_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_visible = !self.settings_visible;
        if self.settings_visible {
            self.search_visible = false;
            self.settings_focus.focus(window, cx);
        }
        cx.notify();
    }

    /// Escape closes an open panel and gives the keyboard back to the page;
    /// otherwise it goes on to the page.
    fn hide_overlays(&mut self, _: &HideOverlays, window: &mut Window, cx: &mut Context<Self>) {
        if !self.search_visible && !self.settings_visible && !self.hidden_panels_open {
            cx.propagate();
            return;
        }
        self.search_visible = false;
        self.settings_visible = false;
        self.hidden_panels_open = false;
        self.page.update(cx, |page, cx| page.focus(window, cx));
        cx.notify();
    }
}

async fn receive_events(
    this: WeakEntity<Browser>,
    mut events: UnboundedReceiver<Event>,
    cx: &mut AsyncWindowContext,
) {
    while let Some(first) = events.next().await {
        let mut batch = vec![first];
        while let Ok(event) = events.try_recv() {
            batch.push(event);
        }
        if this
            .update_in(cx, |browser, window, cx| {
                browser.handle_events(batch, window, cx)
            })
            .is_err()
        {
            return;
        }
    }
}

impl Render for Browser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // A drag that ended outside every drop target leaves no marker.
        if !cx.has_active_drag() {
            self.drop_marker = None;
            self.hover_target = None;
        }
        h_flex()
            .id("browser")
            .key_context("Browser")
            .on_action(cx.listener(Self::new_tab))
            .on_action(cx.listener(Self::toggle_search))
            .on_action(cx.listener(Self::hide_overlays))
            .size_full()
            .bg(style::frame_bg())
            .text_color(cx.theme().foreground)
            .child(self.render_sidebar(cx))
            .child(
                v_flex()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .bg(cx.theme().background)
                    .p_2()
                    .gap_1()
                    .child(self.render_url_bar(cx))
                    .when(self.search_visible, |this| {
                        this.child(self.render_search_bar(cx))
                    })
                    .when(self.settings_visible, |this| {
                        this.child(self.render_settings(cx))
                    })
                    .when_some(self.engine_error.clone(), |this, error| {
                        this.child(
                            div()
                                .p_2()
                                .bg(cx.theme().danger)
                                .text_color(cx.theme().danger_foreground)
                                .child(format!("WebKit engine failed: {error}")),
                        )
                    })
                    .child(div().flex_1().min_h_0().child(self.page.clone())),
            )
    }
}

impl Browser {
    fn render_url_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .gap_1()
            .child(div().flex_1().child(Input::new(&self.url_input)))
            .child(
                Button::new("go")
                    .label("Go")
                    .on_click(cx.listener(|this, _, window, cx| this.navigate(window, cx))),
            )
    }

    fn render_search_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.search_input.read(cx).value();
        let (engine, _) = self.settings.resolve_engine(&query);
        h_flex()
            .gap_2()
            .py_1()
            .child("Search:")
            .child(div().w(px(110.)).child(format!("[{}]", engine.name)))
            .child(div().flex_1().child(Input::new(&self.search_input)))
            .child(
                Button::new("execute-search")
                    .label("Search")
                    .on_click(cx.listener(|this, _, window, cx| this.execute_search(window, cx))),
            )
            .child(
                Button::new("hide-search")
                    .ghost()
                    .icon(IconName::X)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.hide_overlays(&HideOverlays, window, cx)
                    })),
            )
    }

    fn render_settings(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .track_focus(&self.settings_focus)
            .gap_2()
            .p_3()
            .m_2()
            .border_1()
            .rounded_md()
            .border_color(cx.theme().border)
            .child(div().font_weight(FontWeight::BOLD).child("Search Engines"))
            .child(
                h_flex()
                    .gap_2()
                    .flex_wrap()
                    .child("Default engine:")
                    .children(SEARCH_ENGINES.iter().enumerate().map(|(index, engine)| {
                        Button::new(("default-engine", index))
                            .label(format!("{} ({})", engine.name, engine.shortcut))
                            .selected(self.settings.default_engine == index)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.settings.default_engine = index;
                                cx.notify();
                            }))
                    })),
            )
    }
}
