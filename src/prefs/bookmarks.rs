use super::{PrefEntry, boolean, choice};

pub(super) static ENTRIES: &[PrefEntry] = &[
    boolean(
        "tabs.askNewBookmarkPlace",
        true,
        "Choose the folder before saving tabs as bookmarks.",
    ),
    boolean(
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
    boolean(
        "bookmarks.autoCloseBookmarks",
        false,
        "Fold other folders when opening a nonempty bookmark folder.",
    ),
    boolean(
        "bookmarks.autoRemoveOther",
        false,
        "Remove bookmarks directly in Other Bookmarks after opening them.",
    ),
    boolean(
        "bookmarks.highlightOpenBookmarks",
        false,
        "Highlight bookmarks already open in this window.",
    ),
    boolean(
        "bookmarks.activateOpenBookmarkTab",
        false,
        "Activate an existing tab instead of opening a duplicate bookmark.",
    ),
    boolean(
        "bookmarks.showBookmarkLen",
        true,
        "Show the number of entries inside bookmark folders.",
    ),
    boolean(
        "bookmarks.bookmarksRmUndoNote",
        true,
        "Offer to undo non-confirmed bookmark deletions.",
    ),
    boolean(
        "bookmarks.loadBookmarksOnDemand",
        true,
        "Read bookmarks when first used instead of starting a separate load at launch.",
    ),
    boolean(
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
    boolean(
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
    boolean(
        "mouse.bookmarksMidClickActivate",
        false,
        "Activate the new tab after middle-clicking a bookmark.",
    ),
    boolean(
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
    boolean(
        "bookmarks.menuCopyTemplates",
        false,
        "Show named copy templates in the bookmark context menu.",
    ),
    boolean(
        "bookmarks.menuPaste",
        false,
        "Show Paste bookmarks in bookmark and panel context menus.",
    ),
];
