use gpui_kit::*;

use super::{Action, BookmarkOpen, Browser, MenuPage};
use crate::bookmarks::{Kind, Node, Sort};
use crate::prefs::menu::{BOOKMARK_LAYOUT, LayoutEntry, read_layout};

const MAX_DEPTH: usize = 4;

#[derive(Clone, Copy, Default)]
pub(super) struct MenuPath {
    indices: [usize; MAX_DEPTH],
    depth: usize,
}

impl MenuPath {
    fn child(mut self, index: usize) -> Self {
        self.indices[self.depth] = index;
        self.depth += 1;
        self
    }

    pub(super) fn is_root(self) -> bool {
        self.depth == 0
    }

    fn parent(mut self) -> Self {
        self.depth = self.depth.saturating_sub(1);
        self
    }

    fn find<'a>(self, mut entries: &'a [LayoutEntry]) -> Option<(&'a [LayoutEntry], &'a str)> {
        let mut title = "";
        for &index in &self.indices[..self.depth] {
            let LayoutEntry::Submenu { name, items } = entries.get(index)? else {
                return None;
            };
            title = name;
            entries = items;
        }
        Some((entries, title))
    }
}

pub(super) enum MenuRow<A> {
    Item(SharedString, A),
    Divider,
}

impl<A> MenuRow<A> {
    pub(super) fn map<B>(self, convert: impl FnOnce(A) -> B) -> MenuRow<B> {
        match self {
            Self::Item(label, action) => MenuRow::Item(label, convert(action)),
            Self::Divider => MenuRow::Divider,
        }
    }
}

pub(super) fn layout_rows<A>(
    entries: &[LayoutEntry],
    path: MenuPath,
    submenu: impl Fn(MenuPath) -> A,
    resolve: impl Fn(&str) -> Option<(&'static str, A)>,
) -> Vec<MenuRow<A>> {
    let Some((items, title)) = path.find(entries) else {
        return Vec::new();
    };
    let back = (!path.is_root())
        .then(|| MenuRow::Item(format!("‹ {title}").into(), submenu(path.parent())));
    let rows = items
        .iter()
        .enumerate()
        .filter_map(|(index, entry)| match entry {
            LayoutEntry::Action(key) if key == "-" => Some(MenuRow::Divider),
            LayoutEntry::Action(key) => {
                resolve(key).map(|(label, action)| MenuRow::Item(label.into(), action))
            }
            LayoutEntry::Submenu { name, items } if has_available_action(items, &resolve) => Some(
                MenuRow::Item(format!("{name}  ›").into(), submenu(path.child(index))),
            ),
            LayoutEntry::Submenu { .. } => None,
        });
    trim_dividers(back.into_iter().chain(rows))
}

fn has_available_action<A>(
    items: &[LayoutEntry],
    resolve: &impl Fn(&str) -> Option<(&'static str, A)>,
) -> bool {
    items.iter().any(|entry| match entry {
        LayoutEntry::Action(key) => resolve(key).is_some(),
        LayoutEntry::Submenu { items, .. } => has_available_action(items, resolve),
    })
}

fn trim_dividers<A>(items: impl Iterator<Item = MenuRow<A>>) -> Vec<MenuRow<A>> {
    let mut rows = Vec::new();
    for row in items {
        let duplicate =
            matches!(row, MenuRow::Divider) && !matches!(rows.last(), Some(MenuRow::Item(..)));
        if !duplicate {
            rows.push(row);
        }
    }
    if matches!(rows.last(), Some(MenuRow::Divider)) {
        rows.pop();
    }
    rows
}

pub(super) fn bookmark_menu_divider() -> AnyElement {
    div()
        .my_1()
        .h(px(1.))
        .bg(super::style::indent_line())
        .into_any_element()
}

struct Availability {
    single: bool,
    editable: bool,
    folder: bool,
    open: bool,
    sort: bool,
    root: bool,
    private: bool,
}

impl Browser {
    pub(super) fn bookmark_layout_rows(&self, node: &Node, path: MenuPath) -> Vec<MenuRow<Action>> {
        let prefs = self.prefs.borrow();
        let input = prefs.str(BOOKMARK_LAYOUT);
        let mut entries = read_layout(BOOKMARK_LAYOUT, input).expect("validated bookmark layout");
        if path.is_root() && input == crate::prefs::menu::BOOKMARK_DEFAULT {
            for (pref, action) in [
                ("bookmarks.menuCopyTemplates", "copy_templates"),
                ("bookmarks.menuPaste", "paste"),
            ] {
                if prefs.bool(pref) {
                    entries.push(LayoutEntry::Action(action.into()));
                }
            }
        }
        let ids = self.bookmark_menu_selection(node.id);
        let available = Availability {
            single: ids.len() == 1,
            editable: node.parent.is_some() && node.kind != Kind::Separator && ids.len() == 1,
            folder: node.kind == Kind::Folder && ids.len() == 1,
            open: ids
                .iter()
                .filter_map(|id| self.bookmarks.tree.node(*id))
                .any(|node| node.kind != Kind::Separator),
            sort: self.sidebar_search.needle().is_none()
                && (ids.len() > 1 || node.kind == Kind::Folder),
            root: node.parent.is_none(),
            private: self.private,
        };
        layout_rows(
            &entries,
            path,
            |path| Action::Menu(MenuPage::Layout(path)),
            |key| find_bookmark_action(key, &available, self.active_panel, path),
        )
    }
}

fn find_bookmark_action(
    key: &str,
    available: &Availability,
    panel: usize,
    path: MenuPath,
) -> Option<(&'static str, Action)> {
    resolve_open_action(key, available, panel, path)
        .or_else(|| resolve_sort_action(key, available))
        .or_else(|| resolve_create_action(key, available))
        .or_else(|| resolve_bookmark_edit(key, available, path))
}

fn resolve_open_action(
    key: &str,
    available: &Availability,
    panel: usize,
    path: MenuPath,
) -> Option<(&'static str, Action)> {
    if !available.open {
        return None;
    }
    Some(match key {
        "new_tab" => ("New tab", Action::Open(BookmarkOpen::Foreground(panel))),
        "open_window" => ("New window", Action::Open(BookmarkOpen::Window)),
        "open_private" => (
            "Open in private window",
            Action::Open(BookmarkOpen::PrivateWindow),
        ),
        "open_panel" => ("Panel  ›", Action::Menu(MenuPage::Panels(path))),
        "new_panel" => ("New panel", Action::OpenInNewPanel),
        "open_container" if !available.private => {
            ("Container  ›", Action::Menu(MenuPage::Containers(path)))
        }
        "copy_urls" => ("Copy URLs", Action::Copy("%B%U")),
        "copy_titles" => ("Copy titles", Action::Copy("%B%CT")),
        "copy_templates" => (
            "Copy with template  ›",
            Action::Menu(MenuPage::Templates(path)),
        ),
        _ => return None,
    })
}

fn resolve_sort_action(key: &str, available: &Availability) -> Option<(&'static str, Action)> {
    if !available.sort {
        return None;
    }
    let (label, sort, descending) = match key {
        "name_asc" => ("Title A–Z", Sort::Title, false),
        "name_desc" => ("Title Z–A", Sort::Title, true),
        "url_asc" => ("URL A–Z", Sort::Url, false),
        "url_desc" => ("URL Z–A", Sort::Url, true),
        "time_asc" => ("Oldest first", Sort::Added, false),
        "time_desc" => ("Newest first", Sort::Added, true),
        _ => return None,
    };
    Some((label, Action::Sort(sort, descending)))
}

fn resolve_create_action(key: &str, available: &Availability) -> Option<(&'static str, Action)> {
    if !available.single {
        return None;
    }
    Some(match key {
        "create_bookmark" => ("Create bookmark", Action::Create(Kind::Bookmark)),
        "create_folder" => ("Create folder", Action::Create(Kind::Folder)),
        "create_separator" => ("Create separator", Action::Create(Kind::Separator)),
        "as_bookmarks" if available.folder => {
            ("Open as bookmarks panel", Action::OpenAsBookmarksPanel)
        }
        "as_tabs" if available.folder => ("Open as tabs panel", Action::OpenAsTabsPanel),
        _ => return None,
    })
}

fn resolve_bookmark_edit(
    key: &str,
    available: &Availability,
    path: MenuPath,
) -> Option<(&'static str, Action)> {
    Some(match key {
        "edit" if available.editable => ("Edit", Action::Edit),
        "delete" if !available.root => ("Delete", Action::Delete),
        "move" if !available.root => ("Move to  ›", Action::Menu(MenuPage::Move(path))),
        "collapse" if available.root => ("Collapse all folders", Action::Collapse),
        "paste" => ("Paste bookmarks", Action::Paste),
        "edit_layout" => ("Edit menu layout", Action::EditLayout),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{MenuPath, MenuRow, layout_rows};
    use crate::prefs::menu::{BOOKMARK_LAYOUT, read_layout};

    #[test]
    fn custom_layout_puts_paste_and_templates_inside_named_submenu_in_order() {
        let entries = read_layout(
            BOOKMARK_LAYOUT,
            r#"["edit", {"name":"Clipboard", "items":["paste", "copy_templates"]}]"#,
        )
        .unwrap();
        let render = |path| {
            layout_rows(
                &entries,
                path,
                |_| "submenu",
                |key| match key {
                    "edit" => Some(("Edit", "edit")),
                    "copy_templates" => Some(("Copy templates", "copy")),
                    "paste" => Some(("Paste bookmarks", "paste")),
                    _ => None,
                },
            )
        };
        let actual = render(MenuPath::default().child(1));
        let labels: Vec<_> = actual
            .into_iter()
            .filter_map(|row| match row {
                MenuRow::Item(label, _) => Some(label.to_string()),
                MenuRow::Divider => None,
            })
            .collect();
        assert_eq!(labels, ["‹ Clipboard", "Paste bookmarks", "Copy templates"]);
    }
}
