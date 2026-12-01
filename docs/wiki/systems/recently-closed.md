# Recently closed and history

See the [browser spec](../../specs/browser.md) for the contract.

## Tab-menu Undo integration

`Browser::retire_closed_tabs` records a `CloseEntry` before applying its `ClosePlan`. Direct closes and tab-menu closes both use this path.

`ClosedTabs::list()` yields newest close operations first, with each entry in tree order. Both tab-menu Undo and Ctrl+Shift+T call `Browser::undo_close`, which restores the whole newest remaining entry. Do not pop before allocating surfaces: `ClosedTabs::pop()` consumes the entry, while `ClosedTabs::restore()` consumes only the rows the browser can reopen. The store then remaps placement anchors to the new tab IDs.

The stack is local to the browser window. It stores URLs and tree placement, not live WebKit sessions or per-tab back/forward stacks. Restore loads the saved URL through the saved container; the engine still applies site rules.

History uses WebKit's favicon databases and live icons. A visit without an available icon shows the globe. The history store builds its timeline and folded search terms when it opens the JSONL file. The panel requests a range from that timeline and appends only the next batch. It uses session-local visit IDs for selection and deletion. The atomic replacement on deletion preserves imported `t_us` values for retained visits.
