use anyhow::Result;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::v_flex;
use gpui_kit::*;

use super::{BookmarkPopup, View, destination_folder, now, popup_actions, popup_heading};
use crate::bookmarks::{BookmarkId, Bookmarks, Drop, Kind, Node};
use crate::browser::{Browser, SidebarView};

#[derive(Clone, Copy)]
pub(super) enum EditTarget {
    Insert {
        parent: BookmarkId,
        after: Option<BookmarkId>,
    },
    Edit(BookmarkId),
}

pub(super) struct Editor {
    target: EditTarget,
    kind: Kind,
    title: Entity<InputState>,
    url: Option<Entity<InputState>>,
    error: Option<String>,
    _subscriptions: Vec<Subscription>,
}

impl Browser {
    pub(in crate::browser) fn edit_bookmark_row(
        &mut self,
        id: BookmarkId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(node) = self.bookmarks.tree.node(id).cloned() {
            self.open_bookmark_editor(
                EditTarget::Edit(id),
                &node,
                window.mouse_position(),
                window,
                cx,
            );
        }
    }

    pub(super) fn open_bookmark_editor(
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

    pub(super) fn create_bookmark_at(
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
                self.finish_search_menu_action(SidebarView::Bookmarks, window, cx);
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
}

fn insertion_target(node: &Node) -> EditTarget {
    let after = (node.kind != Kind::Folder).then_some(node.id);
    EditTarget::Insert {
        parent: destination_folder(node),
        after,
    }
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

pub(super) fn render_editor(editor: &Editor, cx: &mut Context<Browser>) -> Div {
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
