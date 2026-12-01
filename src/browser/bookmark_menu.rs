//! Bookmark context menus and editors, drawn above the native page surface.

use anyhow::Result;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use super::Browser;
use super::bookmarks_panel::BookmarkOpen;
use super::style::{self, scaled_px};
use crate::bookmarks::{BookmarkId, Bookmarks, Drop, Kind, Node, Sort};

const MENU_WIDTH: f32 = 218.;
const EDITOR_WIDTH: f32 = 320.;
const POPUP_MAX_HEIGHT: f32 = 302.;
const MENU_ROW_HEIGHT: f32 = 29.;

pub(super) struct BookmarkPopup {
    origin: Point<Pixels>,
    view: View,
}

enum View {
    Menu { id: BookmarkId, page: MenuPage },
    Editor(Editor),
    ConfirmDelete(BookmarkId),
    Error(String),
}

#[derive(Clone, Copy)]
enum MenuPage {
    Main,
    Open,
    Panels,
    Sort,
}

#[derive(Clone, Copy)]
enum Action {
    Menu(MenuPage),
    Open(BookmarkOpen),
    Sort(Sort, bool),
    Create(Kind),
    Edit,
    Delete,
}

type MenuItem = (&'static str, Action);

const CREATE_ITEMS: [MenuItem; 3] = [
    ("Create bookmark", Action::Create(Kind::Bookmark)),
    ("Create folder", Action::Create(Kind::Folder)),
    ("Create separator", Action::Create(Kind::Separator)),
];
const SORT_ITEMS: [MenuItem; 6] = [
    ("Title A–Z", Action::Sort(Sort::Title, false)),
    ("Title Z–A", Action::Sort(Sort::Title, true)),
    ("URL A–Z", Action::Sort(Sort::Url, false)),
    ("URL Z–A", Action::Sort(Sort::Url, true)),
    ("Oldest first", Action::Sort(Sort::Added, false)),
    ("Newest first", Action::Sort(Sort::Added, true)),
];

#[derive(Clone, Copy)]
enum EditTarget {
    Insert {
        parent: BookmarkId,
        after: Option<BookmarkId>,
    },
    Edit(BookmarkId),
}

struct Editor {
    target: EditTarget,
    kind: Kind,
    title: Entity<InputState>,
    url: Option<Entity<InputState>>,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl Browser {
    pub(super) fn bookmark_from_toolbar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let existing = self
            .tabs
            .get(&self.active)
            .and_then(|tab| self.bookmarks.tree.find_url(&tab.url))
            .cloned();
        if let Some(node) = existing {
            let origin = window.mouse_position();
            self.open_bookmark_editor(EditTarget::Edit(node.id), &node, origin, window, cx);
            return;
        }
        self.bookmark_tabs(&[self.active], window, cx);
    }

    pub(super) fn open_bookmark_menu(
        &mut self,
        id: BookmarkId,
        origin: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.show_bookmark_popup(
            origin,
            View::Menu {
                id,
                page: MenuPage::Main,
            },
            window,
            cx,
        );
    }

    pub(super) fn show_bookmark_error(
        &mut self,
        error: anyhow::Error,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        log::error!("bookmarks: {error:#}");
        let origin = point(
            scaled_px(style::MARGIN),
            scaled_px(style::SIDEBAR_TOP + style::NAV_HEIGHT),
        );
        self.show_bookmark_popup(origin, View::Error(format!("{error:#}")), window, cx);
    }

    fn show_bookmark_popup(
        &mut self,
        origin: Point<Pixels>,
        view: View,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_logins(cx);
        self.bookmarks.focus.focus(window, cx);
        self.bookmarks.popup = Some(BookmarkPopup { origin, view });
        cx.notify();
    }

    pub(super) fn close_bookmark_popup(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.bookmarks.popup.take().is_none() {
            return false;
        }
        self.focus_content(window, cx);
        cx.notify();
        true
    }

    fn apply_bookmark_menu_action(
        &mut self,
        id: BookmarkId,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(popup) = self.bookmarks.popup.as_ref() else {
            return;
        };
        let Some(node) = self.bookmarks.tree.node(id).cloned() else {
            return;
        };
        let origin = popup.origin;
        match action {
            Action::Menu(page) => {
                self.show_bookmark_popup(origin, View::Menu { id, page }, window, cx)
            }
            Action::Open(target) => {
                self.close_bookmark_popup(window, cx);
                self.finish_search_menu_action(super::SidebarView::Bookmarks, window, cx);
                self.open_bookmark(id, target, window, cx);
            }
            Action::Sort(by, descending) => {
                self.sort_bookmark_folder(&node, by, descending, window, cx)
            }
            Action::Create(kind) => self.create_bookmark_at(&node, kind, origin, window, cx),
            Action::Edit => {
                self.open_bookmark_editor(EditTarget::Edit(id), &node, origin, window, cx)
            }
            Action::Delete => self.request_bookmark_delete(id, origin, window, cx),
        }
    }

    fn open_bookmark_editor(
        &mut self,
        target: EditTarget,
        node: &Node,
        origin: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let editor = self.create_editor(target, node, window, cx);
        let title = editor.title.clone();
        self.show_bookmark_popup(origin, View::Editor(editor), window, cx);
        title.update(cx, |input, cx| {
            input.focus(window, cx);
            input.select_all(window, cx);
        });
    }

    fn create_editor(
        &self,
        target: EditTarget,
        node: &Node,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Editor {
        let title = new_editor_input(&node.title, window, cx);
        let url = (node.kind == Kind::Bookmark)
            .then(|| new_editor_input(node.url.as_deref().unwrap_or_default(), window, cx));
        let subscriptions = std::iter::once(&title)
            .chain(url.iter())
            .map(|input| {
                cx.subscribe_in(input, window, |this, _, event, window, cx| {
                    if matches!(event, InputEvent::PressEnter { .. }) {
                        this.save_editor(window, cx);
                    }
                })
            })
            .collect();
        Editor {
            target,
            kind: node.kind,
            title,
            url,
            error: None,
            _subscriptions: subscriptions,
        }
    }

    fn create_bookmark_at(
        &mut self,
        node: &Node,
        kind: Kind,
        origin: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let target = insertion_target(node);
        if kind == Kind::Separator {
            self.apply_bookmark_operation(
                |tree| save_entry(tree, target, kind, String::new(), None, now()),
                window,
                cx,
            );
            return;
        }
        let draft = Node {
            kind,
            title: String::new(),
            url: None,
            ..node.clone()
        };
        self.open_bookmark_editor(target, &draft, origin, window, cx);
    }

    fn save_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(BookmarkPopup {
            view: View::Editor(editor),
            ..
        }) = self.bookmarks.popup.as_ref()
        else {
            return;
        };
        let target = editor.target;
        let kind = editor.kind;
        let title = editor.title.read(cx).value().trim().to_owned();
        let url = editor
            .url
            .as_ref()
            .map(|input| input.read(cx).value().trim().to_owned());
        let added = now();
        let result =
            self.save_bookmark_change(|tree| save_entry(tree, target, kind, title, url, added), cx);
        match result {
            Ok(()) => {
                self.close_bookmark_popup(window, cx);
                self.finish_search_menu_action(super::SidebarView::Bookmarks, window, cx);
            }
            Err(error) => self.show_editor_error(error, cx),
        }
    }

    fn show_editor_error(&mut self, error: anyhow::Error, cx: &mut Context<Self>) {
        if let Some(BookmarkPopup {
            view: View::Editor(editor),
            ..
        }) = self.bookmarks.popup.as_mut()
        {
            editor.error = Some(format!("{error:#}"));
            cx.notify();
        }
    }

    fn sort_bookmark_folder(
        &mut self,
        node: &Node,
        by: Sort,
        descending: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = destination_folder(node);
        self.apply_bookmark_operation(
            |tree| {
                tree.sort(folder, by, descending);
                Ok(())
            },
            window,
            cx,
        );
    }

    fn request_bookmark_delete(
        &mut self,
        id: BookmarkId,
        origin: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.bookmarks.tree.children(id).is_empty() {
            self.show_bookmark_popup(origin, View::ConfirmDelete(id), window, cx);
            return;
        }
        self.delete_bookmark(id, window, cx);
    }

    fn delete_bookmark(&mut self, id: BookmarkId, window: &mut Window, cx: &mut Context<Self>) {
        self.apply_bookmark_operation(|tree| tree.delete(id), window, cx);
    }

    fn apply_bookmark_operation(
        &mut self,
        change: impl FnOnce(&mut Bookmarks) -> Result<()>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_bookmark_popup(window, cx);
        match self.save_bookmark_change(change, cx) {
            Ok(()) => self.finish_search_menu_action(super::SidebarView::Bookmarks, window, cx),
            Err(error) => self.show_bookmark_error(error, window, cx),
        }
    }

    pub(super) fn render_bookmark_popup(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<Deferred> {
        let popup = self.bookmarks.popup.as_ref()?;
        let width = scaled_px(match popup.view {
            View::Menu { .. } => MENU_WIDTH,
            _ => EDITOR_WIDTH,
        });
        let viewport = window.viewport_size();
        let x = popup.origin.x.min((viewport.width - width).max(px(0.)));
        let y = popup
            .origin
            .y
            .min((viewport.height - scaled_px(POPUP_MAX_HEIGHT)).max(px(0.)));
        let panel = v_flex()
            .id("bookmark-popup")
            .track_focus(&self.bookmarks.focus)
            .absolute()
            .top(y)
            .left(x)
            .w(width)
            .max_w_full()
            .rounded(scaled_px(style::RADIUS))
            .border_1()
            .border_color(style::indent_line())
            .bg(style::frame_bg())
            .text_color(style::toolbar_fg())
            .p_1()
            .shadow_lg()
            .occlude()
            .child(self.render_bookmark_popup_body(&popup.view, cx));
        Some(deferred(
            div()
                .absolute()
                .inset_0()
                .child(bookmark_backdrop(cx))
                .child(panel),
        ))
    }

    fn render_bookmark_popup_body(&self, view: &View, cx: &mut Context<Self>) -> AnyElement {
        match view {
            View::Menu { id, page } => self.render_bookmark_menu(*id, *page, cx),
            View::Editor(editor) => render_editor(editor, cx).into_any_element(),
            View::ConfirmDelete(id) => render_delete_prompt(*id, cx).into_any_element(),
            View::Error(message) => render_bookmark_error(message, cx).into_any_element(),
        }
    }

    fn render_bookmark_menu(
        &self,
        id: BookmarkId,
        page: MenuPage,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(node) = self.bookmarks.tree.node(id) else {
            return div().into_any_element();
        };
        if matches!(page, MenuPage::Panels) {
            return self.render_panel_destinations(id, cx);
        }
        let items = match page {
            MenuPage::Main => main_items(node),
            MenuPage::Open => open_items(self.active_panel),
            MenuPage::Panels => unreachable!("panel destinations are rendered above"),
            MenuPage::Sort => back_to("‹ Sort", MenuPage::Main)
                .chain(SORT_ITEMS)
                .collect(),
        };
        v_flex()
            .children(
                items
                    .into_iter()
                    .enumerate()
                    .map(|(index, (label, action))| {
                        menu_button(index, label).on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.apply_bookmark_menu_action(id, action, window, cx);
                            },
                        ))
                    }),
            )
            .into_any_element()
    }

    fn render_panel_destinations(
        &self,
        bookmark: BookmarkId,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let panels = self.panel_ids().into_iter().map(|panel| {
            (
                self.panel(panel).name.clone(),
                Action::Open(BookmarkOpen::Foreground(panel)),
            )
        });
        let back = ("‹ Panel".to_owned(), Action::Menu(MenuPage::Open));
        v_flex()
            .children(std::iter::once(back).chain(panels).enumerate().map(
                |(index, (label, action))| {
                    menu_button(index, label).on_click(cx.listener(move |this, _, window, cx| {
                        this.apply_bookmark_menu_action(bookmark, action, window, cx);
                    }))
                },
            ))
            .into_any_element()
    }
}

fn destination_folder(node: &Node) -> BookmarkId {
    if node.kind == Kind::Folder {
        node.id
    } else {
        node.parent.unwrap_or(node.id)
    }
}

fn insertion_target(node: &Node) -> EditTarget {
    let after = (node.kind != Kind::Folder).then_some(node.id);
    EditTarget::Insert {
        parent: destination_folder(node),
        after,
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_micros()
}

fn save_entry(
    tree: &mut Bookmarks,
    target: EditTarget,
    kind: Kind,
    title: String,
    url: Option<String>,
    added: i64,
) -> Result<()> {
    match target {
        EditTarget::Edit(id) => tree.edit(id, title, url),
        EditTarget::Insert { parent, after } => {
            let id = tree.insert(parent, kind, title, url, added)?;
            if let Some(anchor) = after {
                tree.move_to(id, Drop::After(anchor))?;
            }
            Ok(())
        }
    }
}

fn main_items(node: &Node) -> Vec<MenuItem> {
    let mut items = Vec::new();
    if node.kind == Kind::Bookmark {
        items.push(("Open in  ›", Action::Menu(MenuPage::Open)));
    }
    items.push(("Sort  ›", Action::Menu(MenuPage::Sort)));
    items.extend(CREATE_ITEMS);
    if node.parent.is_some() && node.kind != Kind::Separator {
        items.push(("Edit", Action::Edit));
    }
    if node.parent.is_some() {
        items.push(("Delete", Action::Delete));
    }
    items
}

fn back_to(label: &'static str, page: MenuPage) -> impl Iterator<Item = MenuItem> {
    std::iter::once((label, Action::Menu(page)))
}

fn open_items(current: usize) -> Vec<MenuItem> {
    back_to("‹ Open in", MenuPage::Main)
        .chain([
            ("New tab", Action::Open(BookmarkOpen::Foreground(current))),
            ("Panel  ›", Action::Menu(MenuPage::Panels)),
        ])
        .collect()
}

fn bookmark_backdrop(cx: &mut Context<Browser>) -> Stateful<Div> {
    div()
        .id("bookmark-backdrop")
        .absolute()
        .inset_0()
        .occlude()
        .on_any_mouse_down(cx.listener(|this, _, window, cx| {
            this.close_bookmark_popup(window, cx);
        }))
}

fn menu_button(index: usize, label: impl Into<SharedString>) -> Button {
    Button::new(("bookmark-menu-item", index))
        .ghost()
        .w_full()
        .h(scaled_px(MENU_ROW_HEIGHT))
        .px_2()
        .text_sm()
        .child(div().w_full().text_left().child(label.into()))
}

fn render_editor(editor: &Editor, cx: &mut Context<Browser>) -> Div {
    let heading = match (editor.target, editor.kind) {
        (EditTarget::Edit(_), Kind::Folder) => "Edit folder",
        (EditTarget::Edit(_), _) => "Edit bookmark",
        (_, Kind::Folder) => "Create folder",
        _ => "Create bookmark",
    };
    v_flex()
        .p_2()
        .gap_2()
        .child(popup_heading(heading))
        .child(editor_field("Title", &editor.title))
        .children(editor.url.as_ref().map(|url| editor_field("URL", url)))
        .children(
            editor
                .error
                .as_ref()
                .map(|message| div().text_sm().child(message.clone())),
        )
        .child(popup_actions("Save", cx, Browser::save_editor))
}

fn new_editor_input(
    value: &str,
    window: &mut Window,
    cx: &mut Context<Browser>,
) -> Entity<InputState> {
    cx.new(|cx| {
        let mut input = InputState::new(window, cx);
        input.set_value(value, window, cx);
        input
    })
}

fn editor_field(label: &'static str, input: &Entity<InputState>) -> Div {
    v_flex()
        .gap_1()
        .text_sm()
        .child(label)
        .child(Input::new(input))
}

fn popup_heading(title: &'static str) -> Div {
    div().text_sm().font_weight(FontWeight::MEDIUM).child(title)
}

fn render_delete_prompt(id: BookmarkId, cx: &mut Context<Browser>) -> Div {
    v_flex()
        .p_2()
        .gap_2()
        .child(popup_heading("Delete folder?"))
        .child(
            div()
                .text_sm()
                .child("This also deletes the bookmarks in this folder."),
        )
        .child(popup_actions("Delete", cx, move |this, window, cx| {
            this.delete_bookmark(id, window, cx)
        }))
}

fn render_bookmark_error(message: &str, cx: &mut Context<Browser>) -> Div {
    v_flex()
        .p_2()
        .gap_2()
        .child(popup_heading("Bookmarks unavailable"))
        .child(div().text_sm().child(message.to_owned()))
        .child(
            Button::new("close-bookmark-error")
                .ghost()
                .child("Close")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.close_bookmark_popup(window, cx);
                })),
        )
}

fn popup_actions(
    label: &'static str,
    cx: &mut Context<Browser>,
    action: impl Fn(&mut Browser, &mut Window, &mut Context<Browser>) + 'static,
) -> Div {
    h_flex()
        .justify_end()
        .gap_2()
        .child(
            Button::new("cancel-bookmark-popup")
                .ghost()
                .child("Cancel")
                .on_click(cx.listener(|this, _, window, cx| {
                    this.close_bookmark_popup(window, cx);
                })),
        )
        .child(
            Button::new("commit-bookmark-popup")
                .primary()
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| action(this, window, cx))),
        )
}
