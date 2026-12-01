//! Bookmark context menus and editors, drawn above the native page surface.

use anyhow::Result;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{h_flex, v_flex};
use gpui_kit::*;

use super::Browser;
use super::bookmarks_panel::BookmarkOpen;
use super::style::{self, scaled_px};
use crate::bookmarks::{BookmarkId, Bookmarks, Drop, Kind, Node, Sort};
use crate::tabs::PanelId;

use super::copy_tabs::named_templates;

mod auxiliary;
mod clipboard;
use clipboard::parse_bookmark_clipboard;
mod edit_entry;
mod folder_picker;
mod keyboard;
use edit_entry::{EditTarget, Editor, render_editor};
pub(super) use folder_picker::FolderAction;
use folder_picker::{FolderPicker, UnusedBookmarks};
use keyboard::{BookmarkMenuKeyboard, Choice};

const MENU_WIDTH: f32 = 218.;
const EDITOR_WIDTH: f32 = 320.;
const POPUP_MAX_HEIGHT: f32 = 302.;
const MENU_ROW_HEIGHT: f32 = 29.;

pub(super) struct BookmarkPopup {
    origin: Point<Pixels>,
    view: View,
    keyboard: BookmarkMenuKeyboard,
}

enum View {
    Menu { id: BookmarkId, page: MenuPage },
    Editor(Editor),
    FolderPicker(FolderPicker),
    UnusedBookmarks(UnusedBookmarks),
    AuxiliaryMenu(Option<PanelId>),
    ConfirmDelete(Vec<BookmarkId>),
    Error(String),
}

#[derive(Clone, Copy)]
enum MenuPage {
    Main,
    Open,
    Panels,
    Containers,
    Move,
    Templates,
    Sort,
}

#[derive(Clone, Copy)]
enum Action {
    Menu(MenuPage),
    Open(BookmarkOpen),
    Sort(Sort, bool),
    Create(Kind),
    Edit,
    Copy(&'static str),
    CopyTemplate(usize),
    Move(BookmarkId),
    Paste,
    OpenInNewPanel,
    OpenAsBookmarksPanel,
    OpenAsTabsPanel,
    Collapse,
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

impl Browser {
    pub(super) fn bookmark_from_toolbar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_bookmarks_loaded(cx);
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
        if !self.selected_bookmark_ids().contains(&id) {
            self.replace_bookmark_selection(&[], None, cx);
        }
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
        self.bookmarks.popup = Some(BookmarkPopup {
            origin,
            view,
            keyboard: BookmarkMenuKeyboard::default(),
        });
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
            Action::Open(_)
            | Action::OpenInNewPanel
            | Action::OpenAsBookmarksPanel
            | Action::OpenAsTabsPanel => {
                self.apply_bookmark_open_action(id, action, window, cx);
            }
            Action::Sort(by, descending) => {
                self.sort_bookmark_selection(id, by, descending, window, cx)
            }
            Action::Create(kind) => self.create_bookmark_at(&node, kind, origin, window, cx),
            Action::Edit => {
                self.open_bookmark_editor(EditTarget::Edit(id), &node, origin, window, cx)
            }
            Action::Copy(template) => self.copy_bookmark_menu(id, template, window, cx),
            Action::CopyTemplate(index) => self.copy_bookmark_template(id, index, window, cx),
            Action::Move(folder) => self.move_bookmark_selection(id, folder, window, cx),
            Action::Paste => self.paste_bookmarks(bookmark_paste_target(&node), window, cx),
            Action::Collapse => {
                self.close_bookmark_popup(window, cx);
                self.collapse_bookmark_folders(cx);
            }
            Action::Delete => {
                self.request_delete_bookmarks(self.bookmark_menu_selection(id), origin, window, cx)
            }
        }
    }

    fn move_bookmark_selection(
        &mut self,
        row: BookmarkId,
        folder: BookmarkId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids = self.bookmark_menu_selection(row);
        self.apply_bookmark_operation(
            |tree| tree.move_selected(&ids, Drop::Inside(folder)),
            window,
            cx,
        );
    }

    fn apply_bookmark_open_action(
        &mut self,
        id: BookmarkId,
        action: Action,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids = self.bookmark_menu_selection(id);
        self.close_bookmark_popup(window, cx);
        self.finish_search_menu_action(super::SidebarView::Bookmarks, window, cx);
        match action {
            Action::Open(target) => self.open_bookmark_set(&ids, target, window, cx),
            Action::OpenInNewPanel => self.open_bookmarks_in_new_tab_panel(&ids, window, cx),
            Action::OpenAsBookmarksPanel => self.open_folder_as_bookmarks_panel(id, window, cx),
            Action::OpenAsTabsPanel => self.open_folder_as_tabs_panel(id, window, cx),
            _ => unreachable!("not a bookmark opening action"),
        }
    }

    fn sort_bookmark_selection(
        &mut self,
        row: BookmarkId,
        by: Sort,
        descending: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ids = self.bookmark_menu_selection(row);
        let folds = self.bookmark_folds();
        self.apply_bookmark_operation(
            |tree| tree.sort_selected(&ids, |id| !folds.is_folded(id), by, descending),
            window,
            cx,
        );
    }

    pub(in crate::browser) fn request_delete_bookmarks(
        &mut self,
        ids: Vec<BookmarkId>,
        origin: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let rows = self.bookmarks.tree.ordered_selection(&ids, true);
        let policy = self.prefs.borrow();
        let warn = match policy.str("bookmarks.warnOnMultiBookmarkDelete") {
            "any" => true,
            "collapsed" => rows.iter().any(|node| {
                self.bookmark_folder_folded(node.id)
                    && !self.bookmarks.tree.children(node.id).is_empty()
            }),
            _ => false,
        };
        let confirm = warn && rows.len() > 1;
        drop(policy);
        if confirm {
            self.show_bookmark_popup(origin, View::ConfirmDelete(ids), window, cx);
        } else {
            self.delete_bookmarks(&ids, !warn, window, cx);
        }
    }

    pub(super) fn delete_bookmarks(
        &mut self,
        ids: &[BookmarkId],
        offer_undo: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_bookmark_popup(window, cx);
        match self.save_bookmark_change(|tree| tree.delete_selected(ids), cx) {
            Ok(deleted) => {
                if offer_undo
                    && !deleted.is_empty()
                    && self.prefs.borrow().bool("bookmarks.bookmarksRmUndoNote")
                {
                    self.show_bookmark_undo(deleted, cx);
                }
                self.finish_search_menu_action(super::SidebarView::Bookmarks, window, cx);
            }
            Err(error) => self.show_bookmark_error(error, window, cx),
        }
    }

    fn copy_bookmark_menu(
        &mut self,
        id: BookmarkId,
        template: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let text = self.format_bookmark_copy(&self.bookmark_menu_selection(id), template);
        if !text.is_empty() {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
        }
        self.close_bookmark_popup(window, cx);
        self.finish_search_menu_action(super::SidebarView::Bookmarks, window, cx);
    }

    fn copy_bookmark_template(
        &mut self,
        id: BookmarkId,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let template = named_templates(self.prefs.borrow().str("sidebar.copy_templates"))
            .nth(index)
            .map(|(_, template)| template.to_owned());
        if let Some(template) = template {
            self.copy_bookmark_menu(id, &template, window, cx);
        }
    }

    fn paste_bookmarks(&mut self, target: Drop, window: &mut Window, cx: &mut Context<Self>) {
        let text = cx
            .read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default();
        let entries = parse_bookmark_clipboard(&text);
        if entries.is_empty() {
            self.show_bookmark_error(
                anyhow::anyhow!("Clipboard has no bookmark URLs"),
                window,
                cx,
            );
            return;
        }
        self.apply_bookmark_operation(
            |tree| tree.insert_saved_at(target, &entries, now()),
            window,
            cx,
        );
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
            View::Menu { .. } | View::AuxiliaryMenu(_) => MENU_WIDTH,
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
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                let enter = event.keystroke.key == "enter";
                let picker = this
                    .bookmarks
                    .popup
                    .as_ref()
                    .is_some_and(|popup| matches!(popup.view, View::FolderPicker(_)));
                if enter && picker {
                    cx.stop_propagation();
                    this.submit_bookmark_folder(window, cx);
                }
            }))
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
            View::FolderPicker(picker) => self.render_folder_picker(picker, cx).into_any_element(),
            View::UnusedBookmarks(confirm) => {
                self.render_unused_bookmarks(confirm, cx).into_any_element()
            }
            View::AuxiliaryMenu(panel) => self.render_auxiliary_bookmark_menu(*panel, cx),
            View::ConfirmDelete(ids) => render_delete_prompt(ids.clone(), cx).into_any_element(),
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
        match page {
            MenuPage::Panels => self.render_panel_destinations(id, cx),
            MenuPage::Containers => self.render_bookmark_containers(id, cx),
            MenuPage::Move => self.render_move_destinations(id, cx),
            MenuPage::Templates => self.render_copy_templates(id, cx),
            _ => self.render_main_bookmark_menu(node, page, cx),
        }
    }

    fn render_main_bookmark_menu(
        &self,
        node: &Node,
        page: MenuPage,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let prefs = self.prefs.borrow();
        let items = match page {
            MenuPage::Main => main_items(
                node,
                self.bookmark_menu_selection(node.id).len(),
                prefs.bool("bookmarks.menuCopyTemplates"),
                prefs.bool("bookmarks.menuPaste"),
                self.sidebar_search.needle().is_some(),
            ),
            MenuPage::Open => open_items(self.active_panel, self.private),
            MenuPage::Sort => back_to("‹ Sort", MenuPage::Main)
                .chain(SORT_ITEMS)
                .collect(),
            _ => unreachable!("submenu rendered separately"),
        };
        render_menu_items(self.bookmark_menu_keyboard(), node.id, items, cx)
    }

    fn render_move_destinations(&self, id: BookmarkId, cx: &mut Context<Self>) -> AnyElement {
        let ids = self.bookmark_menu_selection(id);
        let folders = self.bookmarks.tree.folders(&ids);
        let back = ("‹ Move to".to_owned(), Action::Menu(MenuPage::Main));
        let items = folders.into_iter().map(|(node, depth)| {
            (
                format!("{}{}", "  ".repeat(depth), node.title),
                Action::Move(node.id),
            )
        });
        render_menu_items(
            self.bookmark_menu_keyboard(),
            id,
            std::iter::once(back).chain(items),
            cx,
        )
    }

    fn render_copy_templates(&self, id: BookmarkId, cx: &mut Context<Self>) -> AnyElement {
        let prefs = self.prefs.borrow();
        let back = ("‹ Copy with template", Action::Menu(MenuPage::Main));
        let items = named_templates(prefs.str("sidebar.copy_templates"))
            .enumerate()
            .map(|(index, (name, _))| (name.to_owned(), Action::CopyTemplate(index)));
        render_menu_items(
            self.bookmark_menu_keyboard(),
            id,
            std::iter::once((back.0.to_owned(), back.1)).chain(items),
            cx,
        )
    }

    fn render_bookmark_containers(&self, id: BookmarkId, cx: &mut Context<Self>) -> AnyElement {
        let mut containers: Vec<_> = self.containers.entries().iter().enumerate().collect();
        containers.sort_by_key(|(_, container)| container.name.to_lowercase());
        let entries = [
            ("‹ Container".to_owned(), Action::Menu(MenuPage::Open)),
            (
                "Default container".to_owned(),
                Action::Open(BookmarkOpen::Container(None)),
            ),
        ];
        let named = containers.into_iter().map(|(index, container)| {
            (
                container.name.clone(),
                Action::Open(BookmarkOpen::Container(Some(index))),
            )
        });
        render_menu_items(
            self.bookmark_menu_keyboard(),
            id,
            entries.into_iter().chain(named),
            cx,
        )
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
        let items: Vec<_> = std::iter::once(back).chain(panels).collect();
        let keyboard = self.bookmark_menu_keyboard();
        keyboard.register(
            items
                .iter()
                .map(|(_, action)| Choice::Bookmark(bookmark, *action)),
        );
        v_flex()
            .children(
                items
                    .into_iter()
                    .enumerate()
                    .map(|(index, (label, action))| {
                        keyboard.button(index, label, Choice::Bookmark(bookmark, action), cx)
                    }),
            )
            .into_any_element()
    }

    fn bookmark_menu_keyboard(&self) -> &BookmarkMenuKeyboard {
        &self
            .bookmarks
            .popup
            .as_ref()
            .expect("bookmark menu is open")
            .keyboard
    }
}

fn bookmark_paste_target(node: &Node) -> Drop {
    if node.kind == Kind::Folder {
        Drop::Inside(node.id)
    } else {
        Drop::After(node.id)
    }
}

fn destination_folder(node: &Node) -> BookmarkId {
    if node.kind == Kind::Folder {
        node.id
    } else {
        node.parent.unwrap_or(node.id)
    }
}

fn now() -> i64 {
    chrono::Utc::now().timestamp_micros()
}

fn main_items(
    node: &Node,
    count: usize,
    templates: bool,
    paste: bool,
    searching: bool,
) -> Vec<MenuItem> {
    let mut items = Vec::new();
    if node.parent.is_some() && node.kind != Kind::Separator && count == 1 {
        items.push(("Edit", Action::Edit));
    }
    if node.parent.is_some() {
        items.push(("Delete", Action::Delete));
        items.push(("Move to  ›", Action::Menu(MenuPage::Move)));
    }
    if node.kind != Kind::Separator || count > 1 {
        items.push(("Open in  ›", Action::Menu(MenuPage::Open)));
        items.push(("Copy URLs", Action::Copy("%B%U")));
        items.push(("Copy titles", Action::Copy("%B%CT")));
        if templates {
            items.push(("Copy with template  ›", Action::Menu(MenuPage::Templates)));
        }
    }
    if !searching && (count > 1 || node.kind == Kind::Folder) {
        items.push(("Sort  ›", Action::Menu(MenuPage::Sort)));
    }
    if count == 1 {
        items.extend(CREATE_ITEMS);
        if node.kind == Kind::Folder {
            items.push(("Open as bookmarks panel", Action::OpenAsBookmarksPanel));
            items.push(("Open as tabs panel", Action::OpenAsTabsPanel));
        }
    }
    if node.parent.is_none() {
        items.push(("Collapse all folders", Action::Collapse));
    }
    if paste {
        items.push(("Paste bookmarks", Action::Paste));
    }
    items
}

fn render_menu_items<L: Into<SharedString>>(
    keyboard: &BookmarkMenuKeyboard,
    id: BookmarkId,
    items: impl IntoIterator<Item = (L, Action)>,
    cx: &mut Context<Browser>,
) -> AnyElement {
    let items: Vec<_> = items.into_iter().collect();
    keyboard.register(
        items
            .iter()
            .map(|(_, action)| Choice::Bookmark(id, *action)),
    );
    v_flex()
        .id("bookmark-menu-rows")
        .max_h(scaled_px(POPUP_MAX_HEIGHT - 10.))
        .overflow_y_scroll()
        .track_scroll(&keyboard.scroll)
        .children(
            items
                .into_iter()
                .enumerate()
                .map(|(index, (label, action))| {
                    keyboard.button(index, label, Choice::Bookmark(id, action), cx)
                }),
        )
        .into_any_element()
}

fn back_to(label: &'static str, page: MenuPage) -> impl Iterator<Item = MenuItem> {
    std::iter::once((label, Action::Menu(page)))
}

fn open_items(current: usize, private: bool) -> Vec<MenuItem> {
    back_to("‹ Open in", MenuPage::Main)
        .chain([
            ("New tab", Action::Open(BookmarkOpen::Foreground(current))),
            ("Panel  ›", Action::Menu(MenuPage::Panels)),
            ("New window", Action::Open(BookmarkOpen::Window)),
            (
                "Open in private window",
                Action::Open(BookmarkOpen::PrivateWindow),
            ),
            ("New panel", Action::OpenInNewPanel),
        ])
        .chain((!private).then_some(("Container  ›", Action::Menu(MenuPage::Containers))))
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

fn popup_heading(title: &'static str) -> Div {
    div().text_sm().font_weight(FontWeight::MEDIUM).child(title)
}

fn render_delete_prompt(ids: Vec<BookmarkId>, cx: &mut Context<Browser>) -> Div {
    v_flex()
        .p_2()
        .gap_2()
        .child(popup_heading("Delete bookmarks?"))
        .child(
            div()
                .text_sm()
                .child("This also deletes the contents of selected folders."),
        )
        .child(popup_actions("Delete", cx, move |this, window, cx| {
            this.delete_bookmarks(&ids, false, window, cx)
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
