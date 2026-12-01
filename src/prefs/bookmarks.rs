use super::{PrefEntry, PrefKind, PrefValueRef, sidebar_bool};

const fn choice(
    name: &'static str,
    default: &'static str,
    options: &'static [&'static str],
    description: &'static str,
) -> PrefEntry {
    PrefEntry {
        name,
        kind: PrefKind::Choice(options),
        default: PrefValueRef::Str(default),
        description,
    }
}

pub(super) static ENTRIES: &[PrefEntry] = &[
    sidebar_bool(
        "bookmarks.dnd_move_bookmarks",
        false,
        "Move rather than copy bookmarks between browser windows.",
    ),
    sidebar_bool(
        "tabs.askNewBookmarkPlace",
        true,
        "Choose the folder before saving tabs as bookmarks.",
    ),
    sidebar_bool(
        "tabs.tabsTreeBookmarks",
        true,
        "Save and restore the tab tree as nested bookmark folders.",
    ),
    choice(
        "bookmarks.warnOnMultiBookmarkDelete",
        "collapsed",
        &["any", "collapsed", "none"],
        "Warn before deleting multiple bookmark entries.",
    ),
    sidebar_bool(
        "bookmarks.autoCloseBookmarks",
        false,
        "Fold other folders when opening a nonempty bookmark folder.",
    ),
    sidebar_bool(
        "bookmarks.autoRemoveOther",
        false,
        "Remove bookmarks directly in Other Bookmarks after opening them.",
    ),
    sidebar_bool(
        "bookmarks.highlightOpenBookmarks",
        false,
        "Highlight bookmarks already open in this window.",
    ),
    sidebar_bool(
        "bookmarks.activateOpenBookmarkTab",
        false,
        "Activate an existing tab instead of opening a duplicate bookmark.",
    ),
    sidebar_bool(
        "bookmarks.showBookmarkLen",
        true,
        "Show the number of entries inside bookmark folders.",
    ),
    sidebar_bool(
        "bookmarks.bookmarksRmUndoNote",
        true,
        "Offer to undo non-confirmed bookmark deletions.",
    ),
    sidebar_bool(
        "bookmarks.loadBookmarksOnDemand",
        true,
        "Read bookmarks when first used instead of starting a separate load at launch.",
    ),
    sidebar_bool(
        "bookmarks.pinOpenedBookmarksFolder",
        true,
        "Keep the open folder header visible while scrolling.",
    ),
    choice(
        "bookmarks.oldBookmarksAfterSave",
        "ask",
        &["ask", "del", "keep"],
        "Keep or remove unused entries when saving a tabs panel into an existing folder.",
    ),
    choice(
        "mouse.bookmarksLeftClickAction",
        "open_in_act",
        &["open_in_act", "open_in_new"],
        "Open a bookmark in the active tab or a new tab.",
    ),
    sidebar_bool(
        "mouse.bookmarksLeftClickActivate",
        false,
        "Activate the new tab after left-clicking a bookmark.",
    ),
    choice(
        "mouse.bookmarksLeftClickPos",
        "default",
        &["default", "after"],
        "Place a new bookmark tab at the default position or after the active tab.",
    ),
    choice(
        "mouse.bookmarksMidClickAction",
        "open_in_new",
        &["open_in_new", "edit", "delete"],
        "Open, edit, or delete a bookmark on middle click.",
    ),
    sidebar_bool(
        "mouse.bookmarksMidClickActivate",
        false,
        "Activate the new tab after middle-clicking a bookmark.",
    ),
    sidebar_bool(
        "mouse.bookmarksMidClickRemove",
        false,
        "Remove a bookmark after opening it with a middle click.",
    ),
    choice(
        "mouse.bookmarksMidClickPos",
        "default",
        &["default", "after"],
        "Place a middle-clicked bookmark tab at the default position or after the active tab.",
    ),
    sidebar_bool(
        "bookmarks.menuCopyTemplates",
        false,
        "Show named copy templates in the bookmark context menu.",
    ),
    sidebar_bool(
        "bookmarks.menuPaste",
        false,
        "Show Paste bookmarks in bookmark and panel context menus.",
    ),
];
