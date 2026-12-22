use gpui_kit::component::input::{Input, InputState};
use gpui_kit::component::v_flex;
use gpui_kit::*;
use gpui_widgets::Button;

use super::{BookmarkPopup, View, now, popup_actions, popup_heading};
use crate::bookmarks::{BookmarkId, SavedBookmark};
use crate::browser::Browser;
use crate::browser::bookmarks_panel::SaveBookmarkPanel;
use crate::browser::controls::well;
use crate::browser::style::{self, scaled_px};
use crate::tabs::PanelId;

pub(super) struct FolderPicker {
    heading: &'static str,
    button: &'static str,
    folder: BookmarkId,
    action: FolderAction,
    title: Option<Entity<InputState>>,
}

pub(in crate::browser) enum FolderAction {
    SaveTabs(Vec<SavedBookmark>),
    SavePanel(SaveBookmarkPanel),
    RestorePanel(PanelId),
    LinkTabPanel(PanelId),
    SetPanelRoot(PanelId),
}

pub(super) struct UnusedBookmarks {
    request: SaveBookmarkPanel,
    folder: BookmarkId,
    unused: Vec<BookmarkId>,
}

impl Browser {
    pub(in crate::browser) fn show_bookmark_folder_picker(
        &mut self,
        action: FolderAction,
        folder: BookmarkId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (heading, button) = match &action {
            FolderAction::SaveTabs(_) => ("Save tabs as bookmarks", "Save"),
            FolderAction::SavePanel(request) if request.convert => {
                ("Convert to bookmarks panel", "Convert")
            }
            FolderAction::SavePanel(_) => ("Save panel in bookmarks", "Save"),
            FolderAction::RestorePanel(_) => ("Restore from bookmarks", "Restore"),
            FolderAction::LinkTabPanel(_) => ("Link a bookmark folder", "Link"),
            FolderAction::SetPanelRoot(_) => ("Choose bookmark root folder", "Save"),
        };
        let title = match &action {
            FolderAction::SavePanel(request) => {
                let value = self.panel(request.panel).name.clone();
                Some(cx.new(|cx| {
                    let mut input = InputState::new(window, cx);
                    input.set_value(value, window, cx);
                    input
                }))
            }
            _ => None,
        };
        let picker = FolderPicker {
            heading,
            button,
            action,
            folder,
            title,
        };
        self.show_bookmark_popup(
            window.mouse_position(),
            View::FolderPicker(picker),
            window,
            cx,
        );
    }

    pub(in crate::browser) fn save_tabs_in_bookmark_folder(
        &mut self,
        folder: BookmarkId,
        entries: &[SavedBookmark],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_bookmark_operation(|tree| tree.insert_saved(folder, entries, now()), window, cx);
    }

    pub(super) fn submit_bookmark_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(BookmarkPopup {
            view: View::FolderPicker(picker),
            ..
        }) = self.bookmarks.popup.take()
        else {
            return;
        };
        self.focus_content(window, cx);
        match picker.action {
            FolderAction::SaveTabs(entries) => {
                self.save_tabs_in_bookmark_folder(picker.folder, &entries, window, cx)
            }
            FolderAction::SavePanel(request) => {
                let title = picker
                    .title
                    .map(|input| input.read(cx).value().trim().to_owned());
                self.save_bookmark_panel(request, picker.folder, title, window, cx)
            }
            FolderAction::RestorePanel(panel) => {
                self.restore_bookmark_panel(panel, picker.folder, window, cx)
            }
            FolderAction::LinkTabPanel(panel) => {
                self.link_bookmark_folder(panel, Some(picker.folder), window, cx)
            }
            FolderAction::SetPanelRoot(panel) => {
                self.set_bookmark_panel_root(panel, Some(picker.folder), window, cx)
            }
        }
        cx.notify();
    }

    pub(in crate::browser) fn confirm_unused_bookmarks(
        &mut self,
        request: SaveBookmarkPanel,
        folder: BookmarkId,
        unused: Vec<BookmarkId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let unused = UnusedBookmarks {
            request,
            folder,
            unused,
        };
        self.show_bookmark_popup(
            window.mouse_position(),
            View::UnusedBookmarks(unused),
            window,
            cx,
        );
    }

    fn choose_unused_bookmarks(
        &mut self,
        delete: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(BookmarkPopup {
            view: View::UnusedBookmarks(confirm),
            ..
        }) = self.bookmarks.popup.take()
        else {
            return;
        };
        self.focus_content(window, cx);
        let remove = if delete { &confirm.unused[..] } else { &[] };
        self.finish_bookmark_panel_save(confirm.request, confirm.folder, remove, window, cx);
        cx.notify();
    }

    pub(super) fn render_unused_bookmarks(
        &self,
        confirm: &UnusedBookmarks,
        cx: &mut Context<Self>,
    ) -> Div {
        let detail = format!(
            "{} entries are not in the current tab panel.",
            confirm.unused.len()
        );
        let actions = gpui_kit::component::h_flex()
            .gap_1()
            .justify_end()
            .child(
                Button::new("keep-unused-bookmarks")
                    .ghost()
                    .child("Keep")
                    .accessibility_label("Keep")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.choose_unused_bookmarks(false, window, cx)
                    })),
            )
            .child(
                Button::new("delete-unused-bookmarks")
                    .child("Delete unused")
                    .accessibility_label("Delete unused")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.choose_unused_bookmarks(true, window, cx)
                    })),
            );
        v_flex()
            .p_2()
            .gap_2()
            .child(popup_heading("Keep unused bookmarks?"))
            .child(div().text_sm().child(detail))
            .child(actions)
    }

    pub(super) fn render_folder_picker(
        &self,
        picker: &FolderPicker,
        cx: &mut Context<Self>,
    ) -> Div {
        let folders = self.bookmarks.tree.folders(&[]);
        v_flex()
            .p_2()
            .gap_2()
            .child(popup_heading(picker.heading))
            .children(picker.title.as_ref().map(|title| {
                v_flex()
                    .child("Folder name")
                    .child(well(Input::new(title), title, cx))
            }))
            .child(
                v_flex()
                    .id("bookmark-folders")
                    .max_h(scaled_px(200.))
                    .overflow_y_scroll()
                    .children(folders.into_iter().map(|(node, depth)| {
                        folder_row(node.id, &node.title, depth, picker.folder, cx)
                    })),
            )
            .child(popup_actions(
                picker.button,
                cx,
                Self::submit_bookmark_folder,
            ))
    }
}

fn folder_row(
    id: BookmarkId,
    title: &str,
    depth: usize,
    current: BookmarkId,
    cx: &mut Context<Browser>,
) -> Button {
    Button::new(("bookmark-folder-picker-row", id as usize))
        .ghost()
        .w_full()
        .h(scaled_px(27.))
        .accessibility_label(if id == current {
            format!("{title} (selected)")
        } else {
            title.to_owned()
        })
        .child(
            div()
                .w_full()
                .truncate()
                .pl(scaled_px(depth as f32 * style::INDENT))
                .text_left()
                .child(format!(
                    "{}{}",
                    if id == current { "● " } else { "  " },
                    title
                )),
        )
        .on_click(cx.listener(move |this, _, _, cx| {
            if let Some(BookmarkPopup {
                view: View::FolderPicker(picker),
                ..
            }) = this.bookmarks.popup.as_mut()
            {
                picker.folder = id;
                cx.notify();
            }
        }))
}
