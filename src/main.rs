mod browser_support;

use browser_support::{
    Container, SearchEngine, Settings, Tab, create_container_button, create_tab_row,
    create_webview, default_containers, handle_debug_command, update_container_bar_styles,
    update_tab_styles,
};
use glib::ControlFlow;
use gtk_layout_inspector::server;
use gtk4::gdk;
use gtk4::prelude::*;
use relm4::prelude::*;
use std::time::Duration;
use webkit6::prelude::*;

struct Browser {
    url: String,
    tabs: Vec<Tab>,
    active_tab: usize,
    next_tab_id: usize,
    containers: Vec<Container>,
    selected_container: Option<usize>, // None = show all, Some(id) = filter by container
    settings: Settings,
    search_visible: bool,
    search_query: String,
    settings_visible: bool,
    // Widget references
    container_bar: gtk4::Box,
    tab_list: gtk4::Box,
    content_stack: gtk4::Stack,
    url_entry: gtk4::Entry,
    search_bar: gtk4::Revealer,
    search_entry: gtk4::Entry,
    search_engine_label: gtk4::Label,
    settings_revealer: gtk4::Revealer,
}

#[derive(Debug)]
enum Message {
    UrlChanged(String),
    Navigate,
    NewTab,
    CloseTab(usize),
    SelectTab(usize),
    TitleChanged(usize, String),
    LoadChanged(usize, String),
    // Container
    SelectContainer(Option<usize>), // None = all, Some(id) = specific container
    // Search
    ToggleSearch,
    SearchQueryChanged(String),
    ExecuteSearch,
    HideSearch,
    // Settings
    ToggleSettings,
    SetDefaultSearch(String),
}

#[relm4::component]
impl SimpleComponent for Browser {
    type Init = ();
    type Input = Message;
    type Output = ();

    view! {
        #[root]
        #[name = "window"]
        gtk4::Window {
            set_title: Some("Browser"),
            set_default_size: (1200, 800),

            gtk4::Overlay {
                // Main horizontal layout: sidebar + content
                gtk4::Box {
                    set_orientation: gtk4::Orientation::Horizontal,
                    set_spacing: 0,

                    // Vertical sidebar
                    #[name = "sidebar"]
                    gtk4::Box {
                        set_orientation: gtk4::Orientation::Vertical,
                        set_spacing: 0,
                        set_width_request: 220,
                        add_css_class: "sidebar",

                        // Container group bar (like Sideberry)
                        #[name = "container_bar"]
                        gtk4::Box {
                            set_orientation: gtk4::Orientation::Horizontal,
                            set_spacing: 4,
                            set_margin_all: 6,
                            set_halign: gtk4::Align::Start,
                            add_css_class: "container-bar",
                        },

                        gtk4::Separator {
                            set_orientation: gtk4::Orientation::Horizontal,
                        },

                        // Tab list (scrollable)
                        gtk4::ScrolledWindow {
                            set_vexpand: true,
                            set_hscrollbar_policy: gtk4::PolicyType::Never,

                            #[name = "tab_list"]
                            gtk4::Box {
                                set_orientation: gtk4::Orientation::Vertical,
                                set_spacing: 2,
                                set_margin_all: 4,
                            },
                        },

                        gtk4::Separator {
                            set_orientation: gtk4::Orientation::Horizontal,
                        },

                        // Sidebar buttons
                        gtk4::Box {
                            set_orientation: gtk4::Orientation::Horizontal,
                            set_spacing: 4,
                            set_margin_all: 4,
                            set_halign: gtk4::Align::Center,

                            gtk4::Button {
                                set_icon_name: "list-add-symbolic",
                                set_tooltip_text: Some("New Tab (Ctrl+T)"),
                                connect_clicked => Message::NewTab,
                            },

                            gtk4::Button {
                                set_icon_name: "edit-find-symbolic",
                                set_tooltip_text: Some("Search (Ctrl+F)"),
                                connect_clicked => Message::ToggleSearch,
                            },

                            gtk4::Button {
                                set_icon_name: "emblem-system-symbolic",
                                set_tooltip_text: Some("Settings"),
                                connect_clicked => Message::ToggleSettings,
                            },
                        },
                    },

                    gtk4::Separator {
                        set_orientation: gtk4::Orientation::Vertical,
                    },

                    // Content area
                    gtk4::Box {
                        set_orientation: gtk4::Orientation::Vertical,
                        set_spacing: 4,
                        set_margin_all: 8,
                        set_hexpand: true,

                        // URL bar
                        gtk4::Box {
                            set_orientation: gtk4::Orientation::Horizontal,
                            set_spacing: 4,

                            #[name = "url_entry"]
                            gtk4::Entry {
                                set_hexpand: true,
                                set_placeholder_text: Some("Enter URL..."),
                                connect_activate => Message::Navigate,
                                connect_changed[sender] => move |entry| {
                                    sender.input(Message::UrlChanged(entry.text().to_string()));
                                },
                            },

                            gtk4::Button {
                                set_label: "Go",
                                connect_clicked => Message::Navigate,
                            },
                        },

                        // Search bar (revealed with Ctrl+F)
                        #[name = "search_bar"]
                        gtk4::Revealer {
                            set_transition_type: gtk4::RevealerTransitionType::SlideDown,
                            set_reveal_child: false,

                            gtk4::Box {
                                set_orientation: gtk4::Orientation::Horizontal,
                                set_spacing: 8,
                                add_css_class: "search-bar",
                                set_margin_top: 4,
                                set_margin_bottom: 4,

                                gtk4::Label {
                                    set_label: "Search:",
                                },

                                #[name = "search_engine_label"]
                                gtk4::Label {
                                    set_label: "[Brave]",
                                    set_width_chars: 12,
                                },

                                #[name = "search_entry"]
                                gtk4::Entry {
                                    set_hexpand: true,
                                    set_placeholder_text: Some("Type to search (prefix: g=Google, y=YouTube, a=Amazon...)"),
                                    connect_changed[sender] => move |entry| {
                                        sender.input(Message::SearchQueryChanged(entry.text().to_string()));
                                    },
                                    connect_activate => Message::ExecuteSearch,
                                },

                                gtk4::Button {
                                    set_label: "Search",
                                    connect_clicked => Message::ExecuteSearch,
                                },

                                gtk4::Button {
                                    set_label: "×",
                                    connect_clicked => Message::HideSearch,
                                },
                            },
                        },

                        // Settings panel (revealed when toggled)
                        #[name = "settings_revealer"]
                        gtk4::Revealer {
                            set_transition_type: gtk4::RevealerTransitionType::SlideDown,
                            set_reveal_child: false,

                            gtk4::Frame {
                                set_label: Some("Settings"),
                                set_margin_all: 8,

                                gtk4::Box {
                                    set_orientation: gtk4::Orientation::Vertical,
                                    set_spacing: 12,
                                    set_margin_all: 12,

                                    // Search Engines section
                                    gtk4::Box {
                                        set_orientation: gtk4::Orientation::Vertical,
                                        set_spacing: 4,

                                        gtk4::Label {
                                            set_label: "Search Engines",
                                            set_halign: gtk4::Align::Start,
                                            add_css_class: "heading",
                                        },

                                        gtk4::Label {
                                            set_label: "Default: Brave (b) | Shortcuts: g=Google, y=YouTube, a=Amazon, d=DuckDuckGo, w=Wikipedia",
                                            set_halign: gtk4::Align::Start,
                                            set_wrap: true,
                                        },

                                        gtk4::Box {
                                            set_orientation: gtk4::Orientation::Horizontal,
                                            set_spacing: 8,

                                            gtk4::Label {
                                                set_label: "Default engine:",
                                            },

                                            #[name = "default_search_dropdown"]
                                            gtk4::DropDown {
                                                set_model: Some(&gtk4::StringList::new(&["Brave (b)", "Google (g)", "YouTube (y)", "Amazon (a)", "DuckDuckGo (d)", "Wikipedia (w)"])),
                                                connect_selected_notify[sender] => move |dropdown| {
                                                    let shortcuts = ["b", "g", "y", "a", "d", "w"];
                                                    let selected = dropdown.selected() as usize;
                                                    if let Some(shortcut) = shortcuts.get(selected) {
                                                        sender.input(Message::SetDefaultSearch((*shortcut).to_string()));
                                                    }
                                                },
                                            },
                                        },
                                    },

                                    gtk4::Separator {
                                        set_orientation: gtk4::Orientation::Horizontal,
                                    },

                                    // Containers section
                                    gtk4::Box {
                                        set_orientation: gtk4::Orientation::Vertical,
                                        set_spacing: 4,

                                        gtk4::Label {
                                            set_label: "Containers",
                                            set_halign: gtk4::Align::Start,
                                            add_css_class: "heading",
                                        },

                                        gtk4::Label {
                                            set_label: "Container management coming soon...",
                                            set_halign: gtk4::Align::Start,
                                        },
                                    },

                                    gtk4::Separator {
                                        set_orientation: gtk4::Orientation::Horizontal,
                                    },

                                    // Privacy section
                                    gtk4::Box {
                                        set_orientation: gtk4::Orientation::Vertical,
                                        set_spacing: 4,

                                        gtk4::Label {
                                            set_label: "Privacy",
                                            set_halign: gtk4::Align::Start,
                                            add_css_class: "heading",
                                        },

                                        gtk4::CheckButton {
                                            set_label: Some("Clear cookies on exit"),
                                        },

                                        gtk4::CheckButton {
                                            set_label: Some("Block third-party cookies"),
                                        },
                                    },
                                },
                            },
                        },

                        // Content area - WebView container
                        #[name = "content_stack"]
                        gtk4::Stack {
                            set_vexpand: true,
                            set_hexpand: true,
                        },
                    },
                },
            },
        }
    }

    fn init(
        _init: Self::Init,
        root: Self::Root,
        sender: ComponentSender<Self>,
    ) -> ComponentParts<Self> {
        let widgets = view_output!();
        install_keyboard_shortcuts(&widgets.window, &sender);

        let containers = default_containers();
        populate_container_bar(&widgets.container_bar, &containers, &sender);

        let initial_tab = create_initial_tab(&containers, &sender);
        attach_initial_tab(&widgets.tab_list, &widgets.content_stack, &initial_tab);
        init_debug_server(&widgets.window);

        let model = Browser {
            url: String::new(),
            tabs: vec![initial_tab],
            active_tab: 0,
            next_tab_id: 1,
            containers,
            selected_container: None, // Show all tabs by default
            settings: Settings::default(),
            search_visible: false,
            search_query: String::new(),
            settings_visible: false,
            container_bar: widgets.container_bar.clone(),
            tab_list: widgets.tab_list.clone(),
            content_stack: widgets.content_stack.clone(),
            url_entry: widgets.url_entry.clone(),
            search_bar: widgets.search_bar.clone(),
            search_entry: widgets.search_entry.clone(),
            search_engine_label: widgets.search_engine_label.clone(),
            settings_revealer: widgets.settings_revealer.clone(),
        };

        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            Message::UrlChanged(url) => self.url = url,
            Message::Navigate => self.navigate_active_tab(),
            Message::NewTab => self.open_new_tab(&sender),
            Message::CloseTab(id) => self.close_tab(id),
            Message::SelectTab(id) => self.select_tab(id),
            Message::TitleChanged(tab_id, title) => self.update_tab_title(tab_id, title),
            Message::LoadChanged(tab_id, url) => self.update_tab_url(tab_id, url),
            Message::SelectContainer(container_id) => self.select_container(container_id),
            Message::ToggleSearch => self.toggle_search(),
            Message::SearchQueryChanged(query) => self.update_search_query(query),
            Message::ExecuteSearch => self.execute_search(),
            Message::HideSearch => self.hide_overlays(),
            Message::ToggleSettings => self.toggle_settings(),
            Message::SetDefaultSearch(shortcut) => self.settings.default_search = shortcut,
        }
    }
}

impl Browser {
    fn navigate_active_tab(&mut self) {
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };

        let url = normalized_url(&self.url);
        tab.webview.load_uri(&url);
        tab.url = url;
    }

    fn open_new_tab(&mut self, sender: &ComponentSender<Self>) {
        let tab_id = self.next_tab_id;
        self.next_tab_id += 1;

        let container = self.selected_or_default_container();
        let webview = create_webview(&container.session, tab_id, sender);
        let row = create_tab_row("New Tab", tab_id, container.color, sender, false);

        self.content_stack
            .add_named(&webview, Some(&format!("tab-{}", tab_id)));
        self.tab_list.append(&row);
        self.tabs.push(Tab {
            id: tab_id,
            title: "New Tab".into(),
            url: String::new(),
            container_id: container.id,
            webview,
            row,
        });

        self.active_tab = self.tabs.len() - 1;
        self.url.clear();
        self.url_entry.set_text("");
        update_tab_styles(&self.tabs, self.active_tab);
        self.content_stack
            .set_visible_child_name(&format!("tab-{}", tab_id));
    }

    fn close_tab(&mut self, id: usize) {
        if self.tabs.len() <= 1 {
            return;
        }

        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };

        let tab = self.tabs.remove(index);
        self.tab_list.remove(&tab.row);
        self.content_stack.remove(&tab.webview);

        if self.active_tab >= self.tabs.len() {
            self.active_tab = self.tabs.len() - 1;
        }
        self.sync_active_tab_widgets();
    }

    fn select_tab(&mut self, id: usize) {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return;
        };

        self.active_tab = index;
        self.sync_active_tab_widgets();
    }

    fn update_tab_title(&mut self, tab_id: usize, title: String) {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == tab_id) else {
            return;
        };

        tab.title = title.clone();
        let display_title = truncated_title(&title);
        let Some(label) = tab
            .row
            .last_child()
            .and_then(|widget| widget.downcast::<gtk4::Label>().ok())
        else {
            return;
        };

        label.set_label(&display_title);
    }

    fn update_tab_url(&mut self, tab_id: usize, url: String) {
        let Some(tab) = self.tabs.iter_mut().find(|tab| tab.id == tab_id) else {
            return;
        };

        tab.url = url.clone();
        let Some(active) = self.tabs.get(self.active_tab) else {
            return;
        };
        if active.id != tab_id {
            return;
        }

        self.url = url.clone();
        self.url_entry.set_text(&url);
    }

    fn select_container(&mut self, container_id: Option<usize>) {
        self.selected_container = container_id;
        update_container_bar_styles(&self.container_bar, container_id);

        for tab in &self.tabs {
            let visible = container_id.is_none() || Some(tab.container_id) == container_id;
            tab.row.set_visible(visible);
        }
    }

    fn toggle_search(&mut self) {
        self.search_visible = !self.search_visible;
        self.search_bar.set_reveal_child(self.search_visible);
        if self.search_visible {
            self.search_entry.grab_focus();
            self.hide_settings_panel();
        }
    }

    fn update_search_query(&mut self, query: String) {
        self.search_query = query.clone();
        let engine_name = self.parse_search_engine(&query).0;
        self.search_engine_label
            .set_label(&format!("[{}]", engine_name));
    }

    fn execute_search(&mut self) {
        if self.search_query.is_empty() {
            return;
        }

        let (_, search_url) = self.parse_search_query();
        let Some(tab) = self.tabs.get_mut(self.active_tab) else {
            return;
        };

        tab.webview.load_uri(&search_url);
        tab.url = search_url.clone();
        self.url = search_url;
        self.url_entry.set_text(&self.url);
        self.hide_search_panel();
        self.search_query.clear();
        self.search_entry.set_text("");
    }

    fn hide_overlays(&mut self) {
        self.hide_search_panel();
        self.hide_settings_panel();
    }

    fn toggle_settings(&mut self) {
        self.settings_visible = !self.settings_visible;
        self.settings_revealer
            .set_reveal_child(self.settings_visible);
        if self.settings_visible {
            self.hide_search_panel();
        }
    }

    fn sync_active_tab_widgets(&mut self) {
        let Some(active) = self.tabs.get(self.active_tab) else {
            return;
        };

        self.url = active.url.clone();
        self.url_entry.set_text(&self.url);
        self.content_stack
            .set_visible_child_name(&format!("tab-{}", active.id));
        update_tab_styles(&self.tabs, self.active_tab);
    }

    fn selected_or_default_container(&self) -> &Container {
        let index = self.selected_container.unwrap_or(0);
        &self.containers[index]
    }

    fn hide_search_panel(&mut self) {
        self.search_visible = false;
        self.search_bar.set_reveal_child(false);
    }

    fn hide_settings_panel(&mut self) {
        self.settings_visible = false;
        self.settings_revealer.set_reveal_child(false);
    }

    /// Parse search query to extract engine and actual query
    /// Returns (engine_name, search_url)
    fn parse_search_engine(&self, query: &str) -> (&str, &SearchEngine) {
        let query = query.trim();
        let shortcuts = self.settings.shortcut_map();

        // Check for shortcut prefix (e.g., "g hello world" or "y music video")
        if let Some(space_idx) = query.find(' ') {
            let prefix = &query[..space_idx];
            if let Some(engine) = shortcuts.get(prefix) {
                return (&engine.name, engine);
            }
        }

        // Use default engine
        let default = self.settings.default_engine().unwrap();
        (&default.name, default)
    }

    fn parse_search_query(&self) -> (String, String) {
        let query = self.search_query.trim();
        let shortcuts = self.settings.shortcut_map();

        // Check for shortcut prefix
        if let Some(space_idx) = query.find(' ') {
            let prefix = &query[..space_idx];
            if let Some(engine) = shortcuts.get(prefix) {
                let actual_query = &query[space_idx + 1..];
                return (engine.name.clone(), engine.search_url(actual_query));
            }
        }

        // Use default engine with full query
        let default = self.settings.default_engine().unwrap();
        (default.name.clone(), default.search_url(query))
    }
}

fn install_keyboard_shortcuts(window: &gtk4::Window, sender: &ComponentSender<Browser>) {
    let key_controller = gtk4::EventControllerKey::new();
    let sender = sender.clone();

    key_controller.connect_key_pressed(move |_, key, _, modifier| {
        if modifier.contains(gdk::ModifierType::CONTROL_MASK) {
            match key {
                gdk::Key::f | gdk::Key::F => {
                    sender.input(Message::ToggleSearch);
                    return glib::Propagation::Stop;
                }
                gdk::Key::t | gdk::Key::T => {
                    sender.input(Message::NewTab);
                    return glib::Propagation::Stop;
                }
                _ => {}
            }
        }

        if key == gdk::Key::Escape {
            sender.input(Message::HideSearch);
            return glib::Propagation::Stop;
        }

        glib::Propagation::Proceed
    });

    window.add_controller(key_controller);
}

fn populate_container_bar(
    container_bar: &gtk4::Box,
    containers: &[Container],
    sender: &ComponentSender<Browser>,
) {
    let all_button = create_container_button(None, "view-grid-symbolic", "All", sender, true);
    container_bar.append(&all_button);

    for container in containers {
        let button = create_container_button(
            Some(container.id),
            container.icon,
            &container.name,
            sender,
            false,
        );
        container_bar.append(&button);
    }
}

fn create_initial_tab(containers: &[Container], sender: &ComponentSender<Browser>) -> Tab {
    let container = &containers[0];
    let webview = create_webview(&container.session, 0, sender);
    let row = create_tab_row("New Tab", 0, container.color, sender, true);

    Tab {
        id: 0,
        title: "New Tab".into(),
        url: String::new(),
        container_id: 0,
        webview,
        row,
    }
}

fn attach_initial_tab(tab_list: &gtk4::Box, content_stack: &gtk4::Stack, initial_tab: &Tab) {
    tab_list.append(&initial_tab.row);
    content_stack.add_named(&initial_tab.webview, Some("tab-0"));
    content_stack.set_visible_child_name("tab-0");
}

fn init_debug_server(window: &gtk4::Window) {
    let (mut cmd_rx, guard) = server::init();
    let window_weak = window.downgrade();

    glib::timeout_add_local(Duration::from_millis(50), move || {
        let _guard = &guard;
        while let Ok(cmd) = cmd_rx.try_recv() {
            let Some(window) = window_weak.upgrade() else {
                continue;
            };
            handle_debug_command(cmd, &window);
        }
        ControlFlow::Continue
    });
}

fn normalized_url(url: &str) -> String {
    if url.starts_with("http://") || url.starts_with("https://") {
        return url.to_string();
    }
    format!("https://{}", url)
}

fn truncated_title(title: &str) -> String {
    if title.len() > 25 {
        return format!("{}...", &title[..22]);
    }
    title.to_string()
}

fn main() {
    let app = RelmApp::new("com.browser.container");
    app.run::<Browser>(());
}
