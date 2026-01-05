use glib::ControlFlow;
use gtk4::prelude::*;
use gtk4::gdk;
use gtk_layout_inspector::server::{self, Command};
use gtk_layout_inspector::{dump_widget_tree, find_button_by_label, find_entry_by_placeholder};
use relm4::prelude::*;
use std::collections::HashMap;
use std::time::Duration;
use webkit6::{prelude::*, NetworkSession, WebView};

// Search engine configuration
#[derive(Clone, Debug)]
struct SearchEngine {
    name: String,
    shortcut: String,
    url_template: String, // Use %s for search query
}

impl SearchEngine {
    fn new(name: &str, shortcut: &str, url_template: &str) -> Self {
        Self {
            name: name.to_string(),
            shortcut: shortcut.to_string(),
            url_template: url_template.to_string(),
        }
    }

    fn search_url(&self, query: &str) -> String {
        self.url_template.replace("%s", &urlencoding::encode(query))
    }
}

// Application settings
#[derive(Clone, Debug)]
struct Settings {
    default_search: String, // shortcut of default engine
    search_engines: Vec<SearchEngine>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            default_search: "b".to_string(),
            search_engines: vec![
                SearchEngine::new("Brave", "b", "https://search.brave.com/search?q=%s"),
                SearchEngine::new("Google", "g", "https://www.google.com/search?q=%s"),
                SearchEngine::new("YouTube", "y", "https://www.youtube.com/results?search_query=%s"),
                SearchEngine::new("Amazon", "a", "https://www.amazon.com/s?k=%s"),
                SearchEngine::new("DuckDuckGo", "d", "https://duckduckgo.com/?q=%s"),
                SearchEngine::new("Wikipedia", "w", "https://en.wikipedia.org/wiki/Special:Search?search=%s"),
            ],
        }
    }
}

impl Settings {
    fn get_engine(&self, shortcut: &str) -> Option<&SearchEngine> {
        self.search_engines.iter().find(|e| e.shortcut == shortcut)
    }

    fn default_engine(&self) -> Option<&SearchEngine> {
        self.get_engine(&self.default_search)
    }

    fn shortcut_map(&self) -> HashMap<String, &SearchEngine> {
        self.search_engines.iter().map(|e| (e.shortcut.clone(), e)).collect()
    }
}

// Container with color for visual identification
#[derive(Clone, Debug)]
struct Container {
    id: usize,
    name: String,
    color: &'static str, // CSS color
    icon: &'static str,  // Icon name
    session: NetworkSession,
}

impl Container {
    fn new(id: usize, name: &str, color: &'static str, icon: &'static str) -> Self {
        Self {
            id,
            name: name.to_string(),
            color,
            icon,
            session: NetworkSession::new_ephemeral(),
        }
    }
}

struct Tab {
    id: usize,
    title: String,
    url: String,
    container_id: usize,
    webview: WebView,
    row: gtk4::Box, // Container icon + title
}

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
    sidebar: gtk4::Box,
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

        // Set up keyboard shortcuts
        let key_controller = gtk4::EventControllerKey::new();
        let sender_clone = sender.clone();
        key_controller.connect_key_pressed(move |_, key, _, modifier| {
            if modifier.contains(gdk::ModifierType::CONTROL_MASK) {
                match key {
                    gdk::Key::f | gdk::Key::F => {
                        sender_clone.input(Message::ToggleSearch);
                        return glib::Propagation::Stop;
                    }
                    gdk::Key::t | gdk::Key::T => {
                        sender_clone.input(Message::NewTab);
                        return glib::Propagation::Stop;
                    }
                    _ => {}
                }
            }
            if key == gdk::Key::Escape {
                sender_clone.input(Message::HideSearch);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        widgets.window.add_controller(key_controller);

        // Create default containers with colors and icons
        let containers = vec![
            Container::new(0, "Default", "#4a90d9", "web-browser-symbolic"),
            Container::new(1, "Work", "#e9967a", "folder-documents-symbolic"),
            Container::new(2, "Personal", "#90ee90", "avatar-default-symbolic"),
            Container::new(3, "Shopping", "#dda0dd", "emblem-shopping-cart-symbolic"),
        ];

        // Store widget references
        let sidebar = widgets.sidebar.clone();
        let container_bar = widgets.container_bar.clone();
        let tab_list = widgets.tab_list.clone();
        let content_stack = widgets.content_stack.clone();
        let url_entry = widgets.url_entry.clone();
        let search_bar = widgets.search_bar.clone();
        let search_entry = widgets.search_entry.clone();
        let search_engine_label = widgets.search_engine_label.clone();
        let settings_revealer = widgets.settings_revealer.clone();

        // Create container bar buttons (All + each container)
        let all_btn = create_container_button(None, "view-grid-symbolic", "All", &sender, true);
        container_bar.append(&all_btn);

        for container in &containers {
            let btn = create_container_button(
                Some(container.id),
                container.icon,
                &container.name,
                &sender,
                false,
            );
            container_bar.append(&btn);
        }

        // Create initial tab
        let tab_id = 0;
        let container = &containers[0];
        let webview = create_webview(&container.session, tab_id, &sender);
        let tab_row = create_tab_row("New Tab", tab_id, container.color, &sender, true);

        // Add initial tab row and webview
        tab_list.append(&tab_row);
        content_stack.add_named(&webview, Some("tab-0"));
        content_stack.set_visible_child_name("tab-0");

        // Initialize debug server
        let (mut cmd_rx, _guard) = server::init();
        let window_weak = widgets.window.downgrade();

        glib::timeout_add_local(Duration::from_millis(50), move || {
            let _guard = &_guard;
            while let Ok(cmd) = cmd_rx.try_recv() {
                let Some(window) = window_weak.upgrade() else {
                    continue;
                };
                handle_debug_command(cmd, &window);
            }
            ControlFlow::Continue
        });

        let model = Browser {
            url: String::new(),
            tabs: vec![Tab {
                id: tab_id,
                title: "New Tab".into(),
                url: String::new(),
                container_id: 0,
                webview,
                row: tab_row,
            }],
            active_tab: 0,
            next_tab_id: 1,
            containers,
            selected_container: None, // Show all tabs by default
            settings: Settings::default(),
            search_visible: false,
            search_query: String::new(),
            settings_visible: false,
            sidebar,
            container_bar,
            tab_list,
            content_stack,
            url_entry,
            search_bar,
            search_entry,
            search_engine_label,
            settings_revealer,
        };

        ComponentParts { model, widgets }
    }

    fn update(&mut self, message: Self::Input, sender: ComponentSender<Self>) {
        match message {
            Message::UrlChanged(url) => {
                self.url = url;
            }
            Message::Navigate => {
                if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                    let url = if self.url.starts_with("http://") || self.url.starts_with("https://") {
                        self.url.clone()
                    } else {
                        format!("https://{}", self.url)
                    };
                    tab.webview.load_uri(&url);
                    tab.url = url;
                }
            }
            Message::NewTab => {
                let tab_id = self.next_tab_id;
                self.next_tab_id += 1;

                // Use selected container or default to first one
                let container_id = self.selected_container.unwrap_or(0);
                let container = &self.containers[container_id];
                let webview = create_webview(&container.session, tab_id, &sender);
                let tab_row = create_tab_row("New Tab", tab_id, container.color, &sender, false);

                self.content_stack.add_named(&webview, Some(&format!("tab-{}", tab_id)));
                self.tab_list.append(&tab_row);

                self.tabs.push(Tab {
                    id: tab_id,
                    title: "New Tab".into(),
                    url: String::new(),
                    container_id,
                    webview,
                    row: tab_row,
                });

                self.active_tab = self.tabs.len() - 1;
                self.url.clear();
                self.url_entry.set_text("");
                update_tab_styles(&self.tabs, self.active_tab);
                self.content_stack.set_visible_child_name(&format!("tab-{}", tab_id));
            }
            Message::CloseTab(id) => {
                if self.tabs.len() > 1 {
                    if let Some(idx) = self.tabs.iter().position(|t| t.id == id) {
                        let tab = self.tabs.remove(idx);
                        self.tab_list.remove(&tab.row);
                        self.content_stack.remove(&tab.webview);

                        if self.active_tab >= self.tabs.len() {
                            self.active_tab = self.tabs.len() - 1;
                        }

                        if let Some(active) = self.tabs.get(self.active_tab) {
                            self.url = active.url.clone();
                            self.url_entry.set_text(&self.url);
                            self.content_stack.set_visible_child_name(&format!("tab-{}", active.id));
                        }
                        update_tab_styles(&self.tabs, self.active_tab);
                    }
                }
            }
            Message::SelectTab(id) => {
                if let Some(idx) = self.tabs.iter().position(|t| t.id == id) {
                    self.active_tab = idx;
                    if let Some(tab) = self.tabs.get(idx) {
                        self.url = tab.url.clone();
                        self.url_entry.set_text(&self.url);
                        self.content_stack.set_visible_child_name(&format!("tab-{}", tab.id));
                    }
                    update_tab_styles(&self.tabs, self.active_tab);
                }
            }
            Message::TitleChanged(tab_id, title) => {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
                    tab.title = title.clone();
                    let display_title = if title.len() > 25 {
                        format!("{}...", &title[..22])
                    } else {
                        title
                    };
                    // Update the label inside the row (second child after the icon)
                    if let Some(label) = tab.row.last_child().and_then(|w| w.downcast::<gtk4::Label>().ok()) {
                        label.set_label(&display_title);
                    }
                }
            }
            Message::LoadChanged(tab_id, url) => {
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.id == tab_id) {
                    tab.url = url.clone();
                    if let Some(active) = self.tabs.get(self.active_tab) {
                        if active.id == tab_id {
                            self.url = url.clone();
                            self.url_entry.set_text(&url);
                        }
                    }
                }
            }
            Message::SelectContainer(container_id) => {
                self.selected_container = container_id;
                // Update container bar button styles
                update_container_bar_styles(&self.container_bar, container_id);
                // Filter visible tabs
                for tab in &self.tabs {
                    let visible = container_id.is_none() || Some(tab.container_id) == container_id;
                    tab.row.set_visible(visible);
                }
            }
            // Search messages
            Message::ToggleSearch => {
                self.search_visible = !self.search_visible;
                self.search_bar.set_reveal_child(self.search_visible);
                if self.search_visible {
                    self.search_entry.grab_focus();
                    // Hide settings if open
                    self.settings_visible = false;
                    self.settings_revealer.set_reveal_child(false);
                }
            }
            Message::SearchQueryChanged(query) => {
                self.search_query = query.clone();
                // Update engine label based on prefix
                let engine_name = self.parse_search_engine(&query).0;
                self.search_engine_label.set_label(&format!("[{}]", engine_name));
            }
            Message::ExecuteSearch => {
                if !self.search_query.is_empty() {
                    let (_, search_url) = self.parse_search_query();
                    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                        tab.webview.load_uri(&search_url);
                        tab.url = search_url.clone();
                        self.url = search_url;
                        self.url_entry.set_text(&self.url);
                    }
                    // Hide search bar after search
                    self.search_visible = false;
                    self.search_bar.set_reveal_child(false);
                    self.search_query.clear();
                    self.search_entry.set_text("");
                }
            }
            Message::HideSearch => {
                self.search_visible = false;
                self.search_bar.set_reveal_child(false);
                self.settings_visible = false;
                self.settings_revealer.set_reveal_child(false);
            }
            // Settings messages
            Message::ToggleSettings => {
                self.settings_visible = !self.settings_visible;
                self.settings_revealer.set_reveal_child(self.settings_visible);
                if self.settings_visible {
                    // Hide search if open
                    self.search_visible = false;
                    self.search_bar.set_reveal_child(false);
                }
            }
            Message::SetDefaultSearch(shortcut) => {
                self.settings.default_search = shortcut;
            }
        }
    }
}

impl Browser {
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

fn handle_debug_command(cmd: Command, window: &gtk4::Window) {
    match cmd {
        Command::Dump { respond } => {
            let dump = dump_widget_tree(window);
            let _ = respond.send(dump.to_string());
        }
        Command::DumpJson { respond } => {
            let dump = dump_widget_tree(window);
            let _ = respond.send(dump.to_json());
        }
        Command::Click { label, respond } => {
            if let Some(button) = find_button_by_label(window, &label) {
                button.emit_clicked();
                let _ = respond.send(Ok(()));
            } else {
                let _ = respond.send(Err(format!("Button '{}' not found", label)));
            }
        }
        Command::Input { field, value, respond } => {
            if let Some(entry) = find_entry_by_placeholder(window, &field) {
                entry.set_text(&value);
                let _ = respond.send(Ok(()));
            } else {
                let _ = respond.send(Err(format!("Entry '{}' not found", field)));
            }
        }
        Command::Submit { respond } => {
            if let Some(focus) = gtk4::prelude::GtkWindowExt::focus(window) {
                focus.activate();
                let _ = respond.send(Ok(()));
            } else {
                let _ = respond.send(Err("No focused widget".into()));
            }
        }
        Command::KeyPress { key: _, respond } => {
            let _ = respond.send(Err("KeyPress not implemented".into()));
        }
    }
}

fn create_webview(session: &NetworkSession, tab_id: usize, sender: &ComponentSender<Browser>) -> WebView {
    let webview = WebView::builder()
        .network_session(session)
        .build();

    let sender_clone = sender.clone();
    webview.connect_title_notify(move |wv| {
        if let Some(title) = wv.title() {
            sender_clone.input(Message::TitleChanged(tab_id, title.to_string()));
        }
    });

    let sender_clone = sender.clone();
    webview.connect_uri_notify(move |wv| {
        if let Some(uri) = wv.uri() {
            sender_clone.input(Message::LoadChanged(tab_id, uri.to_string()));
        }
    });

    webview
}

fn create_tab_row(title: &str, tab_id: usize, color: &str, sender: &ComponentSender<Browser>, active: bool) -> gtk4::Box {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    row.set_margin_all(4);
    row.add_css_class("tab-row");

    if active {
        row.add_css_class("active");
    }

    // Container color indicator (circle)
    let icon = gtk4::DrawingArea::new();
    icon.set_size_request(12, 12);
    let color_str = color.to_string();
    icon.set_draw_func(move |_, cr, width, height| {
        let rgba = gdk::RGBA::parse(&color_str).unwrap_or(gdk::RGBA::new(0.5, 0.5, 0.5, 1.0));
        cr.set_source_rgba(rgba.red().into(), rgba.green().into(), rgba.blue().into(), 1.0);
        cr.arc(width as f64 / 2.0, height as f64 / 2.0, 5.0, 0.0, 2.0 * std::f64::consts::PI);
        let _ = cr.fill();
    });

    // Tab title
    let label = gtk4::Label::new(Some(title));
    label.set_hexpand(true);
    label.set_halign(gtk4::Align::Start);
    label.set_ellipsize(gtk4::pango::EllipsizeMode::End);

    row.append(&icon);
    row.append(&label);

    // Click to select
    let gesture = gtk4::GestureClick::new();
    gesture.set_button(1);
    let sender_clone = sender.clone();
    gesture.connect_released(move |_, _, _, _| {
        sender_clone.input(Message::SelectTab(tab_id));
    });
    row.add_controller(gesture);

    // Middle-click to close
    let gesture_middle = gtk4::GestureClick::new();
    gesture_middle.set_button(2);
    let sender_clone = sender.clone();
    gesture_middle.connect_released(move |_, _, _, _| {
        sender_clone.input(Message::CloseTab(tab_id));
    });
    row.add_controller(gesture_middle);

    row
}

fn create_container_button(
    container_id: Option<usize>,
    icon_name: &str,
    tooltip: &str,
    sender: &ComponentSender<Browser>,
    active: bool,
) -> gtk4::Button {
    let button = gtk4::Button::new();
    button.set_icon_name(icon_name);
    button.set_tooltip_text(Some(tooltip));
    button.add_css_class("container-btn");
    button.add_css_class("flat");

    if active {
        button.add_css_class("active");
    }

    // Store container_id as widget name for identification
    let name = container_id.map_or("all".to_string(), |id| format!("container-{}", id));
    button.set_widget_name(&name);

    let sender_clone = sender.clone();
    button.connect_clicked(move |_| {
        sender_clone.input(Message::SelectContainer(container_id));
    });

    button
}

fn update_container_bar_styles(container_bar: &gtk4::Box, selected: Option<usize>) {
    let mut child = container_bar.first_child();
    while let Some(widget) = child {
        if let Ok(button) = widget.clone().downcast::<gtk4::Button>() {
            let name = button.widget_name();
            let is_selected = match selected {
                None => name == "all",
                Some(id) => name == format!("container-{}", id),
            };
            if is_selected {
                button.add_css_class("active");
            } else {
                button.remove_css_class("active");
            }
        }
        child = widget.next_sibling();
    }
}

fn update_tab_styles(tabs: &[Tab], active_idx: usize) {
    for (idx, tab) in tabs.iter().enumerate() {
        if idx == active_idx {
            tab.row.add_css_class("active");
        } else {
            tab.row.remove_css_class("active");
        }
    }
}

fn main() {
    let app = RelmApp::new("com.browser.container");
    app.run::<Browser>(());
}
