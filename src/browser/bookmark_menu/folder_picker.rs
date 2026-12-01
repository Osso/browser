use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::v_flex;
use gpui_kit::*;

use super::{BookmarkPopup, View, now, popup_actions, popup_heading};
use crate::bookmarks::{BookmarkId, SavedBookmark};
use crate::browser::Browser;
use crate::browser::style::{self, scaled_px};

pub(super) struct FolderPicker {
    heading: &'static str,
    button: &'static str,
    folder: BookmarkId,
    action: FolderAction,
}

pub(in crate::browser) enum FolderAction {
    SaveTabs(Vec<SavedBookmark>),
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
        };
        let picker = FolderPicker {
            heading,
            button,
            action,
            folder,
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
        }
        cx.notify();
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
