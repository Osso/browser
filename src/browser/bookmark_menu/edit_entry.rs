use anyhow::Result;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::v_flex;
use gpui_kit::*;
use gpui_widgets::Button;

use super::{BookmarkPopup, View, now, popup_actions, popup_heading};
use crate::bookmarks::{BookmarkId, Bookmarks, Drop, Kind, Node, OTHER};
use crate::browser::controls::well;
use crate::browser::style::scaled_px;
use crate::browser::{Browser, SidebarView};

#[derive(Clone, Copy)]
pub(super) enum EditTarget {
    Insert {
        parent: BookmarkId,
        after: Option<BookmarkId>,
        first: bool,
    },
    Edit(BookmarkId),
}

pub(super) struct Editor {
    target: EditTarget,
    kind: Kind,
    title: Entity<InputState>,
    url: Option<Entity<InputState>>,
    error: Option<String>,
    choosing_folder: bool,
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
            choosing_folder: false,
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
        let expanded = !self.bookmark_folder_folded(node.id);
        let children = self.bookmarks.tree.children(node.id);
        let target = insertion_target(node, kind, expanded, &children);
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

fn insertion_target(node: &Node, kind: Kind, expanded: bool, children: &[&Node]) -> EditTarget {
    let inside = node.kind == Kind::Folder && (expanded || node.parent.is_none());
    if !inside {
        return EditTarget::Insert {
            parent: node.parent.unwrap_or(OTHER),
            after: Some(node.id),
            first: false,
        };
    }
    let after = (kind == Kind::Folder)
        .then(|| {
            children
                .iter()
                .rfind(|child| child.kind == Kind::Folder)
                .map(|child| child.id)
        })
        .flatten();
    EditTarget::Insert {
        parent: node.id,
        after,
        first: kind == Kind::Folder && after.is_none(),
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
        EditTarget::Insert {
            parent,
            after,
            first,
        } => {
            let before = first
                .then(|| tree.children(parent).first().map(|node| node.id))
                .flatten();
            let id = tree.insert(parent, kind, title, url, added)?;
            if let Some(target) = after.map(Drop::After).or_else(|| before.map(Drop::Before)) {
                tree.move_to(id, target)?;
            }
            Ok(())
        }
    }
}

pub(super) fn render_editor(editor: &Editor, browser: &Browser, cx: &mut Context<Browser>) -> Div {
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
        .child(editor_field("Title", &editor.title, cx))
        .children(editor.url.as_ref().map(|url| editor_field("URL", url, cx)))
        .children(render_editor_location(editor, browser, cx))
        .children(
            editor
                .error
                .as_ref()
                .map(|message| div().text_sm().child(message.clone())),
        )
        .child(popup_actions("Save", cx, Browser::save_editor))
}

fn render_editor_location(
    editor: &Editor,
    browser: &Browser,
    cx: &mut Context<Browser>,
) -> Option<Div> {
    let EditTarget::Insert { parent, .. } = editor.target else {
        return None;
    };
    let label = browser
        .bookmarks
        .tree
        .node(parent)
        .map_or("Choose folder", |node| node.title.as_str());
    let toggle = Button::new("create-bookmark-location")
        .ghost()
        .child(format!("Location: {label}"))
        .accessibility_label(format!("Location: {label}"))
        .on_click(cx.listener(|this, _, _, cx| {
            if let Some(editor) = active_editor(this) {
                editor.choosing_folder = !editor.choosing_folder;
                cx.notify();
            }
        }));
    let picker = editor
        .choosing_folder
        .then(|| render_editor_folders(browser, cx));
    Some(v_flex().child(toggle).children(picker))
}

fn active_editor(browser: &mut Browser) -> Option<&mut Editor> {
    let View::Editor(editor) = &mut browser.bookmarks.popup.as_mut()?.view else {
        return None;
    };
    Some(editor)
}

fn render_editor_folders(browser: &Browser, cx: &mut Context<Browser>) -> Stateful<Div> {
    v_flex()
        .id("create-bookmark-location-list")
        .max_h(scaled_px(84.))
        .overflow_y_scroll()
        .children(
            browser
                .bookmarks
                .tree
                .folders(&[])
                .into_iter()
                .map(|(node, depth)| {
                    let id = node.id;
                    Button::new(("create-bookmark-folder", id as usize))
                        .ghost()
                        .child(format!("{}{}", "  ".repeat(depth), node.title))
                        .accessibility_label(node.title.clone())
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(editor) = active_editor(this) {
                                editor.target = EditTarget::Insert {
                                    parent: id,
                                    after: None,
                                    first: true,
                                };
                                editor.choosing_folder = false;
                                cx.notify();
                            }
                        }))
                }),
        )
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

fn editor_field(label: &'static str, input: &Entity<InputState>, cx: &App) -> Div {
    v_flex()
        .gap_1()
        .text_sm()
        .child(label)
        .child(well(Input::new(input), input, cx))
}

#[cfg(test)]
mod tests {
    use super::{EditTarget, insertion_target, save_entry};
    use crate::bookmarks::{Bookmarks, Kind, OTHER, TOOLBAR};

    fn titles(tree: &Bookmarks, parent: u64) -> Vec<String> {
        tree.children(parent)
            .into_iter()
            .map(|node| node.title.clone())
            .collect()
    }

    #[test]
    fn new_entries_append_bookmarks_and_group_folders_after_the_last_folder() {
        let mut tree = Bookmarks::default();
        let add = |tree: &mut Bookmarks, kind, title: &str| {
            let url = (kind == Kind::Bookmark).then(|| format!("https://example.org/{title}"));
            tree.insert(TOOLBAR, kind, title.into(), url, 1).unwrap()
        };
        add(&mut tree, Kind::Folder, "A");
        add(&mut tree, Kind::Folder, "B");
        let page = add(&mut tree, Kind::Bookmark, "page");
        // A fixed root counts as open even when collapsed.
        let save = |tree: &mut Bookmarks, kind, title: &str| {
            let root = tree.node(TOOLBAR).unwrap();
            let target = insertion_target(root, kind, false, &tree.children(TOOLBAR));
            let url = (kind == Kind::Bookmark).then(|| "https://example.org/new".to_owned());
            save_entry(tree, target, kind, title.into(), url, 2).unwrap();
        };
        save(&mut tree, Kind::Folder, "C");
        save(&mut tree, Kind::Bookmark, "last");
        assert_eq!(titles(&tree, TOOLBAR), ["A", "B", "C", "page", "last"]);

        // A collapsed folder or any bookmark gets the new entry right after it.
        let beside = |tree: &mut Bookmarks, title: &str, expanded| {
            let id = tree.children(TOOLBAR)[0].id;
            let target = insertion_target(tree.node(id).unwrap(), Kind::Bookmark, expanded, &[]);
            let url = Some("https://example.org/beside".to_owned());
            save_entry(tree, target, Kind::Bookmark, title.into(), url, 2).unwrap();
        };
        beside(&mut tree, "after A", false);
        assert_eq!(titles(&tree, TOOLBAR)[..3], ["A", "after A", "B"]);
        let first_page = tree.children(TOOLBAR)[1].id;
        tree.move_to(
            first_page,
            crate::bookmarks::Drop::Before(tree.children(TOOLBAR)[0].id),
        )
        .unwrap();
        beside(&mut tree, "after page", true);
        assert_eq!(titles(&tree, TOOLBAR)[..3], ["after A", "after page", "A"]);

        // Editing keeps the entry in place.
        save_entry(
            &mut tree,
            EditTarget::Edit(page),
            Kind::Bookmark,
            "renamed".into(),
            Some("https://example.org/renamed".into()),
            3,
        )
        .unwrap();
        assert_eq!(
            titles(&tree, TOOLBAR),
            ["after A", "after page", "A", "B", "C", "renamed", "last"]
        );
        assert_eq!(
            tree.node(page).unwrap().url.as_deref(),
            Some("https://example.org/renamed")
        );
    }

    #[test]
    fn folded_folder_places_separator_beside_it_and_open_folder_places_new_folder_first() {
        let mut tree = Bookmarks::default();
        let folder = tree
            .insert(OTHER, Kind::Folder, "Reference".into(), None, 1)
            .unwrap();
        tree.insert(
            folder,
            Kind::Bookmark,
            "Manual".into(),
            Some("https://example.org/manual".into()),
            2,
        )
        .unwrap();
        let closed = insertion_target(tree.node(folder).unwrap(), Kind::Separator, false, &[]);
        save_entry(&mut tree, closed, Kind::Separator, String::new(), None, 3).unwrap();
        let open = insertion_target(
            tree.node(folder).unwrap(),
            Kind::Folder,
            true,
            &tree.children(folder),
        );
        save_entry(&mut tree, open, Kind::Folder, "Drafts".into(), None, 4).unwrap();
        assert_eq!(tree.children(OTHER)[1].kind, Kind::Separator);
        let titles: Vec<_> = tree
            .children(folder)
            .into_iter()
            .map(|node| node.title.as_str())
            .collect();
        assert_eq!(titles, ["Drafts", "Manual"]);
    }
}
