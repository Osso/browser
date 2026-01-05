use glib::ControlFlow;
use gtk4::prelude::*;
use gtk_layout_inspector::server::{self, Command};
use gtk_layout_inspector::{dump_widget_tree, find_button_by_label, find_entry_by_placeholder};
use relm4::prelude::*;
use std::time::Duration;
use webkit6::{prelude::*, NetworkSession, WebView};

struct Tab {
    id: usize,
    title: String,
    url: String,
    container_id: usize,
    webview: WebView,
    button: gtk4::Button,
}

struct Browser {
    url: String,
    tabs: Vec<Tab>,
    active_tab: usize,
    next_tab_id: usize,
    containers: Vec<NetworkSession>,
    // Widget references for dynamic updates
    tab_box: gtk4::Box,
    content_stack: gtk4::Stack,
    url_entry: gtk4::Entry,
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

            gtk4::Box {
                set_orientation: gtk4::Orientation::Vertical,
                set_spacing: 4,
                set_margin_all: 8,

                // Tab bar
                gtk4::Box {
                    set_orientation: gtk4::Orientation::Horizontal,
                    set_spacing: 2,

                    #[name = "tab_box"]
                    gtk4::Box {
                        set_orientation: gtk4::Orientation::Horizontal,
                        set_spacing: 2,
                    },

                    gtk4::Button {
                        set_label: "+",
                        connect_clicked => Message::NewTab,
                    },
                },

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

                // Content area - WebView container
                #[name = "content_stack"]
                gtk4::Stack {
                    set_vexpand: true,
                    set_hexpand: true,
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

        // Create default container (ephemeral session for isolation)
        let default_session = NetworkSession::new_ephemeral();

        // Create initial tab
        let tab_id = 0;
        let webview = create_webview(&default_session, tab_id, &sender);
        let tab_button = create_tab_button("New Tab", tab_id, &sender, true);

        // Store widget references
        let tab_box = widgets.tab_box.clone();
        let content_stack = widgets.content_stack.clone();
        let url_entry = widgets.url_entry.clone();

        // Add initial tab button and webview
        tab_box.append(&tab_button);
        content_stack.add_named(&webview, Some("tab-0"));
        content_stack.set_visible_child_name("tab-0");

        // Initialize debug server
        let (mut cmd_rx, _guard) = server::init();
        let window_weak = widgets.window.downgrade();

        // Keep guard alive by moving it into the closure
        glib::timeout_add_local(Duration::from_millis(50), move || {
            let _guard = &_guard; // Keep guard alive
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
                button: tab_button,
            }],
            active_tab: 0,
            next_tab_id: 1,
            containers: vec![default_session],
            tab_box,
            content_stack,
            url_entry,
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

                // Use container 0 for now (default)
                let session = &self.containers[0];
                let webview = create_webview(session, tab_id, &sender);
                let tab_button = create_tab_button("New Tab", tab_id, &sender, false);

                // Add to stack and tab bar
                self.content_stack.add_named(&webview, Some(&format!("tab-{}", tab_id)));
                self.tab_box.append(&tab_button);

                self.tabs.push(Tab {
                    id: tab_id,
                    title: "New Tab".into(),
                    url: String::new(),
                    container_id: 0,
                    webview,
                    button: tab_button,
                });

                // Switch to new tab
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
                        self.tab_box.remove(&tab.button);
                        self.content_stack.remove(&tab.webview);

                        if self.active_tab >= self.tabs.len() {
                            self.active_tab = self.tabs.len() - 1;
                        }

                        // Switch to current active tab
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
                    // Truncate title for button
                    let display_title = if title.len() > 20 {
                        format!("{}...", &title[..17])
                    } else {
                        title
                    };
                    tab.button.set_label(&display_title);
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
        }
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
            // Key press simulation not implemented yet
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

fn create_tab_button(title: &str, tab_id: usize, sender: &ComponentSender<Browser>, active: bool) -> gtk4::Button {
    let button = gtk4::Button::with_label(title);
    if active {
        button.add_css_class("suggested-action");
    }

    // Left-click to select tab
    let sender_clone = sender.clone();
    button.connect_clicked(move |_| {
        sender_clone.input(Message::SelectTab(tab_id));
    });

    // Middle-click to close tab
    let gesture = gtk4::GestureClick::new();
    gesture.set_button(2); // Middle button
    let sender_clone = sender.clone();
    gesture.connect_released(move |_, _, _, _| {
        sender_clone.input(Message::CloseTab(tab_id));
    });
    button.add_controller(gesture);

    button
}

fn update_tab_styles(tabs: &[Tab], active_idx: usize) {
    for (idx, tab) in tabs.iter().enumerate() {
        if idx == active_idx {
            tab.button.add_css_class("suggested-action");
        } else {
            tab.button.remove_css_class("suggested-action");
        }
    }
}

fn main() {
    let app = RelmApp::new("com.browser.container");
    app.run::<Browser>(());
}
