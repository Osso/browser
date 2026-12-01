# Recently closed and history

See the [browser spec](../../specs/browser.md) for the contract.

## Tab-menu Undo integration

`Browser::apply_tab_close` records a `CloseEntry` before it removes the tree rows. Direct closes and tab-menu closes use this path.

`ClosedTabs::list()` yields newest close operations first, with each entry in tree order. Tab-menu Undo and Ctrl+Shift+T call `Browser::undo_close` to restore the newest remaining entry. A notification uses the tab IDs from its own close operation. After the browser creates the replacement tabs, `ClosedTabs::restore()` consumes only their rows and remaps placement anchors to the new tab IDs.

The stack is local to the browser window. It stores URLs and tree placement, not live WebKit sessions or per-tab back/forward stacks. Restore loads the saved URL through the saved container; the engine still applies site rules.

History uses WebKit's favicon databases and live icons. A visit without an available icon shows the globe. The history store builds its timeline and folded search terms when it opens the JSONL file. The panel requests a range from that timeline and appends only the next batch. It uses session-local visit IDs for selection and deletion. The atomic replacement on deletion preserves imported `t_us` values for retained visits.
