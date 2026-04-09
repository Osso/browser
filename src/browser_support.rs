use crate::{Browser, Message};
use gtk_layout_inspector::server::{Command, ScreenshotData};
use gtk_layout_inspector::{dump_widget_tree, find_button_by_label, find_entry_by_placeholder};
use gtk4::gdk;
use gtk4::prelude::*;
use relm4::prelude::*;
use std::collections::HashMap;
use webkit6::{NetworkSession, WebView, prelude::*};

#[derive(Clone, Debug)]
pub struct SearchEngine {
    pub name: String,
    pub shortcut: String,
    pub url_template: String,
}

impl SearchEngine {
    pub fn new(name: &str, shortcut: &str, url_template: &str) -> Self {
        Self {
            name: name.to_string(),
            shortcut: shortcut.to_string(),
            url_template: url_template.to_string(),
        }
    }

    pub fn search_url(&self, query: &str) -> String {
        self.url_template.replace("%s", &urlencoding::encode(query))
    }
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub default_search: String,
    pub search_engines: Vec<SearchEngine>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            default_search: "b".to_string(),
            search_engines: vec![
                SearchEngine::new("Brave", "b", "https://search.brave.com/search?q=%s"),
                SearchEngine::new("Google", "g", "https://www.google.com/search?q=%s"),
                SearchEngine::new(
                    "YouTube",
                    "y",
                    "https://www.youtube.com/results?search_query=%s",
                ),
                SearchEngine::new("Amazon", "a", "https://www.amazon.com/s?k=%s"),
                SearchEngine::new("DuckDuckGo", "d", "https://duckduckgo.com/?q=%s"),
                SearchEngine::new(
                    "Wikipedia",
                    "w",
                    "https://en.wikipedia.org/wiki/Special:Search?search=%s",
                ),
            ],
        }
    }
}

impl Settings {
    pub fn get_engine(&self, shortcut: &str) -> Option<&SearchEngine> {
        self.search_engines
            .iter()
            .find(|engine| engine.shortcut == shortcut)
    }

    pub fn default_engine(&self) -> Option<&SearchEngine> {
        self.get_engine(&self.default_search)
    }

    pub fn shortcut_map(&self) -> HashMap<String, &SearchEngine> {
        self.search_engines
            .iter()
            .map(|engine| (engine.shortcut.clone(), engine))
            .collect()
    }
}

#[derive(Clone, Debug)]
pub struct Container {
    pub id: usize,
    pub name: String,
    pub color: &'static str,
    pub icon: &'static str,
    pub session: NetworkSession,
}

impl Container {
    pub fn new(id: usize, name: &str, color: &'static str, icon: &'static str) -> Self {
        Self {
            id,
            name: name.to_string(),
            color,
            icon,
            session: NetworkSession::new_ephemeral(),
        }
    }
}

pub struct Tab {
    pub id: usize,
    pub title: String,
    pub url: String,
    pub container_id: usize,
    pub webview: WebView,
    pub row: gtk4::Box,
}

pub fn default_containers() -> Vec<Container> {
    vec![
        Container::new(0, "Default", "#4a90d9", "web-browser-symbolic"),
        Container::new(1, "Work", "#e9967a", "folder-documents-symbolic"),
        Container::new(2, "Personal", "#90ee90", "avatar-default-symbolic"),
        Container::new(3, "Shopping", "#dda0dd", "emblem-shopping-cart-symbolic"),
    ]
}

pub fn handle_debug_command(cmd: Command, window: &gtk4::Window) {
    match cmd {
        Command::Dump { respond } => {
            let _ = respond.send(widget_dump(window));
        }
        Command::DumpJson { respond } => {
            let _ = respond.send(widget_dump_json(window));
        }
        Command::Click { label, respond } => {
            let _ = respond.send(click_labeled_button(window, &label));
        }
        Command::Input {
            field,
            value,
            respond,
        } => {
            let _ = respond.send(input_placeholder(window, &field, &value));
        }
        Command::Submit { respond } => {
            let _ = respond.send(submit_focused_widget(window));
        }
        Command::KeyPress { key: _, respond } => {
            let _ = respond.send(Err("KeyPress not implemented".into()));
        }
        Command::Screenshot { respond } => {
            let _ = respond.send(ScreenshotData::capture_with_retry(window, 3, 50));
        }
    }
}

fn widget_dump(window: &gtk4::Window) -> String {
    let dump = dump_widget_tree(window);
    dump.to_string()
}

fn widget_dump_json(window: &gtk4::Window) -> String {
    let dump = dump_widget_tree(window);
    dump.to_json()
}

fn click_labeled_button(window: &gtk4::Window, label: &str) -> Result<(), String> {
    if let Some(button) = find_button_by_label(window, label) {
        button.emit_clicked();
        return Ok(());
    }

    Err(format!("Button '{}' not found", label))
}

fn input_placeholder(window: &gtk4::Window, field: &str, value: &str) -> Result<(), String> {
    if let Some(entry) = find_entry_by_placeholder(window, field) {
        entry.set_text(value);
        return Ok(());
    }

    Err(format!("Entry '{}' not found", field))
}

fn submit_focused_widget(window: &gtk4::Window) -> Result<(), String> {
    if let Some(focus) = gtk4::prelude::GtkWindowExt::focus(window) {
        focus.activate();
        return Ok(());
    }

    Err("No focused widget".into())
}

pub fn create_webview(
    session: &NetworkSession,
    tab_id: usize,
    sender: &ComponentSender<Browser>,
) -> WebView {
    let webview = WebView::builder().network_session(session).build();

    let sender_clone = sender.clone();
    webview.connect_title_notify(move |webview| {
        if let Some(title) = webview.title() {
            sender_clone.input(Message::TitleChanged(tab_id, title.to_string()));
        }
    });

    let sender_clone = sender.clone();
    webview.connect_uri_notify(move |webview| {
        if let Some(uri) = webview.uri() {
            sender_clone.input(Message::LoadChanged(tab_id, uri.to_string()));
        }
    });

    webview
}

pub fn create_tab_row(
    title: &str,
    tab_id: usize,
    color: &str,
    sender: &ComponentSender<Browser>,
    active: bool,
) -> gtk4::Box {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    row.set_margin_all(4);
    row.add_css_class("tab-row");
    if active {
        row.add_css_class("active");
    }

    row.append(&create_tab_indicator(color));
    row.append(&create_tab_label(title));
    add_tab_select_controller(&row, tab_id, sender);
    add_tab_close_controller(&row, tab_id, sender);
    row
}

fn create_tab_indicator(color: &str) -> gtk4::DrawingArea {
    let indicator = gtk4::DrawingArea::new();
    indicator.set_size_request(12, 12);

    let color = color.to_string();
    indicator.set_draw_func(move |_, cr, width, height| {
        let rgba = gdk::RGBA::parse(&color).unwrap_or(gdk::RGBA::new(0.5, 0.5, 0.5, 1.0));
        cr.set_source_rgba(
            rgba.red().into(),
            rgba.green().into(),
            rgba.blue().into(),
            1.0,
        );
        cr.arc(
            width as f64 / 2.0,
            height as f64 / 2.0,
            5.0,
            0.0,
            2.0 * std::f64::consts::PI,
        );
        let _ = cr.fill();
    });

    indicator
}

fn create_tab_label(title: &str) -> gtk4::Label {
    let label = gtk4::Label::new(Some(title));
    label.set_hexpand(true);
    label.set_halign(gtk4::Align::Start);
    label.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    label
}

fn add_tab_select_controller(row: &gtk4::Box, tab_id: usize, sender: &ComponentSender<Browser>) {
    let gesture = gtk4::GestureClick::new();
    gesture.set_button(1);

    let sender = sender.clone();
    gesture.connect_released(move |_, _, _, _| {
        sender.input(Message::SelectTab(tab_id));
    });
    row.add_controller(gesture);
}

fn add_tab_close_controller(row: &gtk4::Box, tab_id: usize, sender: &ComponentSender<Browser>) {
    let gesture = gtk4::GestureClick::new();
    gesture.set_button(2);

    let sender = sender.clone();
    gesture.connect_released(move |_, _, _, _| {
        sender.input(Message::CloseTab(tab_id));
    });
    row.add_controller(gesture);
}

pub fn create_container_button(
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

    let name = container_id.map_or("all".to_string(), |id| format!("container-{}", id));
    button.set_widget_name(&name);

    let sender = sender.clone();
    button.connect_clicked(move |_| {
        sender.input(Message::SelectContainer(container_id));
    });

    button
}

pub fn update_container_bar_styles(container_bar: &gtk4::Box, selected: Option<usize>) {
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

pub fn update_tab_styles(tabs: &[Tab], active_idx: usize) {
    for (index, tab) in tabs.iter().enumerate() {
        if index == active_idx {
            tab.row.add_css_class("active");
        } else {
            tab.row.remove_css_class("active");
        }
    }
}
