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

    fn find(self, mut entries: &[LayoutEntry]) -> Option<(&[LayoutEntry], &str)> {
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

pub(super) struct MenuItem<A> {
    pub(super) label: SharedString,
    pub(super) icon: Option<&'static [u8]>,
    pub(super) action: Option<A>,
}

impl<A> MenuItem<A> {
    pub(super) fn new(label: impl Into<SharedString>, action: A) -> Self {
        Self {
            label: label.into(),
            icon: None,
            action: Some(action),
        }
    }

    pub(super) fn with_icon(mut self, icon: Option<&'static [u8]>) -> Self {
        self.icon = icon;
        self
    }

    pub(super) fn enabled(mut self, enabled: bool) -> Self {
        if !enabled {
            self.action = None;
        }
        self
    }
}

pub(super) enum MenuRow<A> {
    Item(MenuItem<A>),
    Divider,
}

impl<A> MenuRow<A> {
    pub(super) fn map<B>(self, convert: impl FnOnce(A) -> B) -> MenuRow<B> {
        match self {
            Self::Item(item) => MenuRow::Item(MenuItem {
                label: item.label,
                icon: item.icon,
                action: item.action.map(convert),
            }),
            Self::Divider => MenuRow::Divider,
        }
    }
}

pub(super) fn layout_rows<A>(
    entries: &[LayoutEntry],
    path: MenuPath,
    submenu: impl Fn(MenuPath) -> A,
    resolve: impl Fn(&str) -> Option<MenuItem<A>>,
    show_disabled: bool,
) -> Vec<MenuRow<A>> {
    layout_rows_expanding(
        entries,
        path,
        submenu,
        |key| resolve(key).into_iter().collect(),
        show_disabled,
    )
}

fn layout_rows_expanding<A>(
    entries: &[LayoutEntry],
    path: MenuPath,
    submenu: impl Fn(MenuPath) -> A,
    resolve: impl Fn(&str) -> Vec<MenuItem<A>>,
    show_disabled: bool,
) -> Vec<MenuRow<A>> {
    let Some((items, title)) = path.find(entries) else {
        return Vec::new();
    };
    let visible = |key: &str| {
        resolve(key)
            .into_iter()
            .filter(|item| show_disabled || item.action.is_some())
    };
    let back = (!path.is_root())
        .then(|| MenuRow::Item(MenuItem::new(format!("‹ {title}"), submenu(path.parent()))));
    let rows = items
        .iter()
        .enumerate()
        .flat_map(|(index, entry)| match entry {
            LayoutEntry::Action(key) if key == "-" => vec![MenuRow::Divider],
            LayoutEntry::Action(key) => visible(key).map(MenuRow::Item).collect(),
            LayoutEntry::Submenu { name, items }
                if has_available_action(items, &|key| visible(key).next().is_some()) =>
            {
                vec![MenuRow::Item(MenuItem::new(
                    format!("{name}  ›"),
                    submenu(path.child(index)),
                ))]
            }
            LayoutEntry::Submenu { .. } => vec![],
        });
    back.into_iter().chain(trim_dividers(rows)).collect()
}

fn has_available_action(items: &[LayoutEntry], resolve: &impl Fn(&str) -> bool) -> bool {
    items.iter().any(|entry| match entry {
        LayoutEntry::Action(key) => key != "-" && resolve(key),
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
    #[cfg(feature = "containers")]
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
            #[cfg(feature = "containers")]
            private: self.private,
        };
        layout_rows_expanding(
            &entries,
            path,
            |path| Action::Menu(MenuPage::Layout(path)),
            |key| self.resolve_bookmark_items(key, &available, ids.len(), path),
            prefs.bool("menu.show_disabled"),
        )
    }

    fn resolve_bookmark_items(
        &self,
        key: &str,
        available: &Availability,
        #[cfg(feature = "containers")] count: usize,
        #[cfg(not(feature = "containers"))] _count: usize,
        path: MenuPath,
    ) -> Vec<MenuItem<Action>> {
        match key {
            "open_panel" => self.bookmark_panel_destinations(available.open),
            #[cfg(feature = "containers")]
            "open_container" => self.bookmark_container_destinations(available, count),
            #[cfg(not(feature = "containers"))]
            "open_container" => Vec::new(),
            _ => find_bookmark_action(key, available, self.active_panel, path)
                .into_iter()
                .collect(),
        }
    }

    fn bookmark_panel_destinations(&self, open: bool) -> Vec<MenuItem<Action>> {
        self.panel_ids()
            .into_iter()
            .map(|id| {
                let panel = self.panel(id);
                Action::Open(BookmarkOpen::Background(id))
                    .row(format!("Open in {}", panel.name))
                    .with_icon(Some(panel.icon.asset()))
                    .enabled(open)
            })
            .collect()
    }

    #[cfg(feature = "containers")]
    fn bookmark_container_destinations(
        &self,
        available: &Availability,
        count: usize,
    ) -> Vec<MenuItem<Action>> {
        let default = (available.folder || count > 1).then(|| {
            Action::Open(BookmarkOpen::Container(None))
                .row("Open in default container")
                .enabled(available.open)
        });
        let named = self
            .menu_containers()
            .filter(|_| !available.private)
            .map(|container| {
                let icon = crate::panel_layout::PanelIcon::container_icon(&container.icon);
                Action::Open(BookmarkOpen::Container(Some(container.id.clone())))
                    .row(format!("Open in {}", container.name))
                    .with_icon(Some(icon.asset()))
                    .enabled(available.open)
            });
        default.into_iter().chain(named).collect()
    }
}

fn find_bookmark_action(
    key: &str,
    available: &Availability,
    panel: usize,
    path: MenuPath,
) -> Option<MenuItem<Action>> {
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
) -> Option<MenuItem<Action>> {
    let (label, action) = match key {
        "new_tab" => ("New tab", Action::Open(BookmarkOpen::Foreground(panel))),
        "open_window" => ("New window", Action::Open(BookmarkOpen::Window)),
        "open_private" => (
            "Open in private window",
            Action::Open(BookmarkOpen::PrivateWindow),
        ),
        "new_panel" => ("New panel", Action::OpenInNewPanel),
        "copy_urls" => ("Copy URLs", Action::Copy("%B%U")),
        "copy_titles" => ("Copy titles", Action::Copy("%B%CT")),
        "copy_templates" => (
            "Copy with template  ›",
            Action::Menu(MenuPage::Templates(path)),
        ),
        _ => return None,
    };
    Some(action.row(label).enabled(available.open))
}

fn resolve_sort_action(key: &str, available: &Availability) -> Option<MenuItem<Action>> {
    let (label, sort, descending) = match key {
        "name_asc" => ("Title A–Z", Sort::Title, false),
        "name_desc" => ("Title Z–A", Sort::Title, true),
        "url_asc" => ("URL A–Z", Sort::Url, false),
        "url_desc" => ("URL Z–A", Sort::Url, true),
        "time_asc" => ("Oldest first", Sort::Added, false),
        "time_desc" => ("Newest first", Sort::Added, true),
        _ => return None,
    };
    Some(
        Action::Sort(sort, descending)
            .row(label)
            .enabled(available.sort),
    )
}

fn resolve_create_action(key: &str, available: &Availability) -> Option<MenuItem<Action>> {
    let item = match key {
        "create_bookmark" => Action::Create(Kind::Bookmark).row("Create bookmark"),
        "create_folder" => Action::Create(Kind::Folder).row("Create folder"),
        "create_separator" => Action::Create(Kind::Separator).row("Create separator"),
        "as_bookmarks" => Action::OpenAsBookmarksPanel
            .row("Open as bookmarks panel")
            .enabled(available.folder),
        "as_tabs" => Action::OpenAsTabsPanel
            .row("Open as tabs panel")
            .enabled(available.folder),
        _ => return None,
    };
    Some(item.enabled(available.single))
}

fn resolve_bookmark_edit(
    key: &str,
    available: &Availability,
    path: MenuPath,
) -> Option<MenuItem<Action>> {
    Some(match key {
        "edit" => Action::Edit.row("Edit").enabled(available.editable),
        "delete" => Action::Delete.row("Delete").enabled(!available.root),
        "move" => Action::Menu(MenuPage::Move(path))
            .row("Move to  ›")
            .enabled(!available.root),
        "collapse" if available.root => Action::Collapse.row("Collapse all folders"),
        "paste" => Action::Paste.row("Paste bookmarks"),
        "edit_layout" => Action::EditLayout.row("Edit menu layout"),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::{Availability, MenuItem, MenuPath, MenuRow, find_bookmark_action, layout_rows};
    use crate::prefs::menu::{BOOKMARK_LAYOUT, LayoutEntry, read_layout};

    fn action(key: &str) -> LayoutEntry {
        LayoutEntry::Action(key.into())
    }

    fn submenu(name: &str, items: Vec<LayoutEntry>) -> LayoutEntry {
        LayoutEntry::Submenu {
            name: name.into(),
            items,
        }
    }

    fn render(entries: &[LayoutEntry], indices: &[usize], show_disabled: bool) -> Vec<String> {
        let path = indices
            .iter()
            .fold(MenuPath::default(), |path, &index| path.child(index));
        let rows = layout_rows(
            entries,
            path,
            |path| format!("menu{:?}", &path.indices[..path.depth]),
            |key| match key {
                "open" => Some(MenuItem::new("Open", "open".to_owned())),
                "off" => Some(MenuItem::new("Off", "off".to_owned()).enabled(false)),
                _ => None,
            },
            show_disabled,
        );
        rows.into_iter()
            .map(|row| match row {
                MenuRow::Item(item) => {
                    let action = item.action.unwrap_or_else(|| "disabled".into());
                    format!("{}={action}", item.label)
                }
                MenuRow::Divider => "---".into(),
            })
            .collect()
    }

    #[test]
    fn layout_rows_hide_unavailable_entries_and_collapse_dividers() {
        let entries = [
            action("-"),
            action("open"),
            action("-"),
            action("-"),
            action("off"),
            submenu("Outer", vec![submenu("Inner", vec![action("open")])]),
            submenu("Hidden", vec![action("-"), action("off")]),
            action("-"),
        ];
        assert_eq!(
            render(&entries, &[], false),
            ["Open=open", "---", "Outer  ›=menu[5]"]
        );
        assert_eq!(
            render(&entries, &[], true),
            [
                "Open=open",
                "---",
                "Off=disabled",
                "Outer  ›=menu[5]",
                "Hidden  ›=menu[6]"
            ]
        );
        // Nested pages go back one level and trim their own leading divider.
        assert_eq!(
            render(&entries, &[5], false),
            ["‹ Outer=menu[]", "Inner  ›=menu[5, 0]"]
        );
        assert_eq!(
            render(&entries, &[5, 0], false),
            ["‹ Inner=menu[5]", "Open=open"]
        );
        assert_eq!(
            render(&entries, &[6], true),
            ["‹ Hidden=menu[]", "Off=disabled"]
        );
        // A stale path that names an action instead of a submenu renders nothing.
        assert!(render(&entries, &[1], true).is_empty());
    }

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
                    "edit" => Some(MenuItem::new("Edit", "edit")),
                    "copy_templates" => Some(MenuItem::new("Copy templates", "copy")),
                    "paste" => Some(MenuItem::new("Paste bookmarks", "paste")),
                    _ => None,
                },
                true,
            )
        };
        let actual = render(MenuPath::default().child(1));
        let labels: Vec<_> = actual
            .into_iter()
            .filter_map(|row| match row {
                MenuRow::Item(item) => Some(item.label.to_string()),
                MenuRow::Divider => None,
            })
            .collect();
        assert_eq!(labels, ["‹ Clipboard", "Paste bookmarks", "Copy templates"]);
    }

    const BOOKMARK_KEYS: [&str; 24] = [
        "new_tab",
        "open_window",
        "open_private",
        "new_panel",
        "copy_urls",
        "copy_titles",
        "copy_templates",
        "name_asc",
        "name_desc",
        "url_asc",
        "url_desc",
        "time_asc",
        "time_desc",
        "create_bookmark",
        "create_folder",
        "create_separator",
        "as_bookmarks",
        "as_tabs",
        "edit",
        "delete",
        "move",
        "collapse",
        "paste",
        "edit_layout",
    ];

    type AvailabilityChange = fn(&mut Availability);

    fn everything() -> Availability {
        Availability {
            single: true,
            editable: true,
            folder: true,
            open: true,
            sort: true,
            root: false,
            private: false,
        }
    }

    /// Labels of the disabled rows, with `+label` for rows that only appear
    /// under this availability.
    fn disabled(available: &Availability) -> Vec<String> {
        let baseline: Vec<_> = BOOKMARK_KEYS
            .iter()
            .filter_map(|key| find_bookmark_action(key, &everything(), 0, MenuPath::default()))
            .map(|item| item.label)
            .collect();
        BOOKMARK_KEYS
            .iter()
            .chain(&["unknown"])
            .filter_map(|key| find_bookmark_action(key, available, 0, MenuPath::default()))
            .filter_map(
                |item| match (item.action.is_some(), baseline.contains(&item.label)) {
                    (true, true) => None,
                    (true, false) => Some(format!("+{}", item.label)),
                    (false, _) => Some(item.label.to_string()),
                },
            )
            .collect()
    }

    #[test]
    fn every_bookmark_menu_key_resolves_to_a_row() {
        let root = Availability {
            root: true,
            ..everything()
        };
        for key in BOOKMARK_KEYS {
            let path = MenuPath::default();
            let found = find_bookmark_action(key, &everything(), 0, path)
                .or_else(|| find_bookmark_action(key, &root, 0, path));
            assert!(found.is_some(), "{key}");
        }
    }

    #[test]
    fn bookmark_rows_are_disabled_by_the_matching_selection_state() {
        assert_eq!(disabled(&everything()), Vec::<String>::new());
        let open = [
            "New tab",
            "New window",
            "Open in private window",
            "New panel",
            "Copy URLs",
            "Copy titles",
            "Copy with template  ›",
        ];
        let sort = [
            "Title A–Z",
            "Title Z–A",
            "URL A–Z",
            "URL Z–A",
            "Oldest first",
            "Newest first",
        ];
        let single = [
            "Create bookmark",
            "Create folder",
            "Create separator",
            "Open as bookmarks panel",
            "Open as tabs panel",
        ];
        let cases: [(AvailabilityChange, &[&str]); 6] = [
            (|state| state.open = false, &open),
            (|state| state.sort = false, &sort),
            (|state| state.single = false, &single),
            (
                |state| state.folder = false,
                &["Open as bookmarks panel", "Open as tabs panel"],
            ),
            (|state| state.editable = false, &["Edit"]),
            (
                |state| state.root = true,
                &["Delete", "Move to  ›", "+Collapse all folders"],
            ),
        ];
        for (change, expected) in cases {
            let mut available = everything();
            change(&mut available);
            assert_eq!(disabled(&available), expected);
        }
    }
}
