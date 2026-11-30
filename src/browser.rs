//! The browser window: container bar, tab sidebar, URL bar, search bar,
//! settings panel and the page.

use std::collections::HashMap;
use std::rc::Rc;

use futures::StreamExt as _;
use futures::channel::mpsc::UnboundedReceiver;
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{ActiveTheme as _, Selectable as _, h_flex, v_flex};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::engine::{Command, Engine, Event, Frame, TabId};
use crate::page::Page;
use crate::settings::{SEARCH_ENGINES, Settings, normalized_url, truncated_title};

actions!(browser, [NewTab, ToggleSearch, HideOverlays]);

pub fn bind_keys(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("ctrl-t", NewTab, None),
        KeyBinding::new("ctrl-f", ToggleSearch, None),
        KeyBinding::new("escape", HideOverlays, None),
    ]);
}

struct Container {
    name: &'static str,
    color: u32,
    icon: IconName,
}

const CONTAINERS: &[Container] = &[
    Container {
        name: "Default",
        color: 0x4a90d9,
        icon: IconName::Globe,
    },
    Container {
        name: "Work",
        color: 0xe9967a,
        icon: IconName::Briefcase,
    },
    Container {
        name: "Personal",
        color: 0x90ee90,
        icon: IconName::User,
    },
    Container {
        name: "Shopping",
        color: 0xdda0dd,
        icon: IconName::ShoppingCart,
    },
];

pub fn container_count() -> usize {
    CONTAINERS.len()
}

struct Tab {
    id: TabId,
    title: String,
    url: String,
    container: usize,
}

pub struct Browser {
    engine: Rc<Engine>,
    page: Entity<Page>,
    tabs: Vec<Tab>,
    active: TabId,
    next_tab_id: TabId,
    /// `None` shows the tabs of every container.
    selected_container: Option<usize>,
    settings: Settings,
    search_visible: bool,
    settings_visible: bool,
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
            tabs: Vec::new(),
            active: 0,
            next_tab_id: 0,
            selected_container: None,
            settings: Settings::default(),
            search_visible: false,
            settings_visible: false,
            url_input,
            search_input,
            engine_error: None,
            _subscriptions: subscriptions,
        };
        browser.open_tab(0, window, cx);
        browser
    }

    fn handle_events(&mut self, events: Vec<Event>, window: &mut Window, cx: &mut Context<Self>) {
        for event in latest_frames_only(events) {
            match event {
                Event::Frame { tab, frame } => self.show_frame(tab, frame, cx),
                Event::Title { tab, title } => {
                    if let Some(t) = self.tab_mut(tab) {
                        t.title = title;
                        cx.notify();
                    }
                }
                Event::Uri { tab, uri } => self.update_uri(tab, uri, window, cx),
                Event::Cursor { tab, cursor } => {
                    self.page
                        .update(cx, |page, cx| page.set_cursor(tab, cursor, cx));
                }
                Event::Failed(message) => {
                    self.engine_error = Some(message);
                    cx.notify();
                }
            }
        }
    }

    fn show_frame(&mut self, tab: TabId, frame: Frame, cx: &mut Context<Self>) {
        self.page
            .update(cx, |page, cx| page.show_frame(tab, frame, cx));
    }

    fn update_uri(&mut self, tab: TabId, uri: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tab_mut(tab) else {
            return;
        };
        t.url = uri.clone();
        if tab == self.active {
            self.url_input
                .update(cx, |input, cx| input.set_value(uri, window, cx));
        }
        cx.notify();
    }

    fn tab_mut(&mut self, id: TabId) -> Option<&mut Tab> {
        self.tabs.iter_mut().find(|t| t.id == id)
    }

    fn open_tab(&mut self, container: usize, window: &mut Window, cx: &mut Context<Self>) {
        let id = self.next_tab_id;
        self.next_tab_id += 1;
        self.engine.send(Command::Open { tab: id, container });
        self.tabs.push(Tab {
            id,
            title: "New Tab".into(),
            url: String::new(),
            container,
        });
        self.select_tab(id, window, cx);
        self.url_input
            .update(cx, |input, cx| input.focus(window, cx));
    }

    fn new_tab(&mut self, _: &NewTab, window: &mut Window, cx: &mut Context<Self>) {
        self.open_tab(self.selected_container.unwrap_or(0), window, cx);
    }

    fn close_tab(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        if self.tabs.len() <= 1 {
            return;
        }
        let Some(index) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        self.tabs.remove(index);
        self.engine.send(Command::Close(id));
        self.page.update(cx, |page, _| page.remove_tab(id));
        if id == self.active {
            let next = self.tabs[index.min(self.tabs.len() - 1)].id;
            self.select_tab(next, window, cx);
        }
        cx.notify();
    }

    fn select_tab(&mut self, id: TabId, window: &mut Window, cx: &mut Context<Self>) {
        self.active = id;
        let url = self
            .tabs
            .iter()
            .find(|t| t.id == id)
            .map(|t| t.url.clone())
            .unwrap_or_default();
        self.url_input
            .update(cx, |input, cx| input.set_value(url, window, cx));
        self.page.update(cx, |page, cx| page.set_active(id, cx));
        cx.notify();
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
        self.load(normalized_url(&text), window, cx);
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

    fn toggle_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_visible = !self.settings_visible;
        if self.settings_visible {
            self.search_visible = false;
        }
        cx.notify();
    }

    /// Escape closes an open panel; otherwise it goes on to the page.
    fn hide_overlays(&mut self, _: &HideOverlays, _: &mut Window, cx: &mut Context<Self>) {
        if !self.search_visible && !self.settings_visible {
            cx.propagate();
            return;
        }
        self.search_visible = false;
        self.settings_visible = false;
        cx.notify();
    }

    fn select_container(&mut self, container: Option<usize>, cx: &mut Context<Self>) {
        self.selected_container = container;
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

/// Drops frames that a later frame of the same tab in the batch replaces.
fn latest_frames_only(events: Vec<Event>) -> Vec<Event> {
    let mut last_frame: HashMap<TabId, usize> = HashMap::new();
    for (index, event) in events.iter().enumerate() {
        if let Event::Frame { tab, .. } = event {
            last_frame.insert(*tab, index);
        }
    }
    events
        .into_iter()
        .enumerate()
        .filter(|(index, event)| match event {
            Event::Frame { tab, .. } => last_frame[tab] == *index,
            _ => true,
        })
        .map(|(_, event)| event)
        .collect()
}

impl Render for Browser {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        h_flex()
            .id("browser")
            .key_context("Browser")
            .on_action(cx.listener(Self::new_tab))
            .on_action(cx.listener(Self::toggle_search))
            .on_action(cx.listener(Self::hide_overlays))
            .size_full()
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .child(self.render_sidebar(cx))
            .child(
                v_flex()
                    .flex_1()
                    .h_full()
                    .min_w_0()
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
    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        v_flex()
            .w(px(220.))
            .h_full()
            .flex_none()
            .bg(theme.sidebar)
            .border_r_1()
            .border_color(theme.sidebar_border)
            .child(self.render_container_bar(cx))
            .child(
                v_flex()
                    .id("tab-list")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .p_1()
                    .gap_0p5()
                    .children(
                        self.tabs
                            .iter()
                            .filter(|t| self.selected_container.is_none_or(|c| c == t.container))
                            .map(|t| self.render_tab_row(t, cx)),
                    ),
            )
            .child(
                h_flex()
                    .justify_center()
                    .gap_1()
                    .p_1()
                    .border_t_1()
                    .border_color(cx.theme().sidebar_border)
                    .child(
                        Button::new("new-tab")
                            .ghost()
                            .icon(IconName::Plus)
                            .tooltip("New Tab (Ctrl+T)")
                            .on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.new_tab(&NewTab, window, cx)
                                }),
                            ),
                    )
                    .child(
                        Button::new("search")
                            .ghost()
                            .icon(IconName::Search)
                            .tooltip("Search (Ctrl+F)")
                            .selected(self.search_visible)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.toggle_search(&ToggleSearch, window, cx)
                            })),
                    )
                    .child(
                        Button::new("settings")
                            .ghost()
                            .icon(IconName::Settings)
                            .tooltip("Settings")
                            .selected(self.settings_visible)
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_settings(cx))),
                    ),
            )
    }

    fn render_container_bar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let all = Button::new("container-all")
            .ghost()
            .icon(IconName::LayoutGrid)
            .tooltip("All")
            .selected(self.selected_container.is_none())
            .on_click(cx.listener(|this, _, _, cx| this.select_container(None, cx)));
        h_flex()
            .gap_1()
            .p_1p5()
            .border_b_1()
            .border_color(cx.theme().sidebar_border)
            .child(all)
            .children(CONTAINERS.iter().enumerate().map(|(index, container)| {
                Button::new(("container", index))
                    .ghost()
                    .icon(container.icon)
                    .tooltip(container.name)
                    .selected(self.selected_container == Some(index))
                    .on_click(
                        cx.listener(move |this, _, _, cx| this.select_container(Some(index), cx)),
                    )
            }))
    }

    fn render_tab_row(&self, tab: &Tab, cx: &mut Context<Self>) -> Stateful<Div> {
        let id = tab.id;
        let active = id == self.active;
        let theme = cx.theme();
        h_flex()
            .id(("tab", id as usize))
            .gap_2()
            .px_2()
            .py_1()
            .rounded_md()
            .when(active, |row| {
                row.bg(theme.sidebar_accent)
                    .text_color(theme.sidebar_accent_foreground)
            })
            .hover(|row| row.bg(theme.sidebar_accent))
            .child(
                div()
                    .size(px(10.))
                    .flex_none()
                    .rounded_full()
                    .bg(rgb(CONTAINERS[tab.container].color)),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(truncated_title(&tab.title)),
            )
            .on_click(cx.listener(move |this, _, window, cx| this.select_tab(id, window, cx)))
            .on_mouse_down(
                MouseButton::Middle,
                cx.listener(move |this, _, window, cx| this.close_tab(id, window, cx)),
            )
    }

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

#[cfg(test)]
mod tests {
    use super::{Event, Frame, TabId, latest_frames_only};

    fn frame(tab: TabId, marker: u8) -> Event {
        Event::Frame {
            tab,
            frame: Frame {
                width: 1,
                height: 1,
                bgra: vec![marker; 4],
            },
        }
    }

    #[test]
    fn only_the_newest_frame_per_tab_survives_and_order_is_kept() {
        let events = vec![
            frame(1, 10),
            Event::Title {
                tab: 1,
                title: "a".into(),
            },
            frame(2, 20),
            frame(1, 11),
        ];
        let kept: Vec<String> = latest_frames_only(events)
            .into_iter()
            .map(|event| match event {
                Event::Frame { tab, frame } => format!("frame {tab} {}", frame.bgra[0]),
                Event::Title { title, .. } => format!("title {title}"),
                other => format!("{other:?}"),
            })
            .collect();
        assert_eq!(kept, ["title a", "frame 2 20", "frame 1 11"]);
    }
}
