# Sidebery Wave 3: selection, search, and shortcut targeting

This matrix covers the 81 row IDs in the Sidebery audit against browser `93f4eb8`. A range assigns the same status and reason to each ID. **Seat** means a private graphical check; **unit** means a Rust behavior test; **source** means no direct behavior test of that row. A verified seat case does not prove every preference combination. See the [browser spec](../../specs/browser.md#sidebar-mouse-and-shortcuts) for the native contract and the [Wave 2 baseline](sidebar-input-coverage.md) for earlier results.

| Audit IDs | Feature | Status | Reason and proof |
| --- | --- | --- | --- |
| 24 | `selLen` | MATCHED | VERIFIED (seat + source): `sidebar.selection_count` defaults to on and shows counts for one or more selected items. |
| 84 | `searchPanelSwitch` | MATCHED | VERIFIED (seat): the default keeps the query between two named Bookmark panels and applies it to the new root; a type change clears it. |
| 86 | `searchMenuTrig` | MATCHED | VERIFIED (seat + source): a result menu action clears the query by default; `search.menu_trigger` can keep it. Tab, Bookmark, and History menu actions use this policy. |
| 91 | Bookmark search and alternate panel switching | MATCHED | VERIFIED (seat + unit): the alternate shortcut can preview a second named Bookmark panel without changing the original panel, and the result set uses that panel's root. |
| 94 | Search focus, clear, Escape, and result controls | MATCHED | VERIFIED (seat): row navigation, activation, result menus, and restoration work across the tested views. Select-all covers tabs and bookmarks, not History, as in the reference. |
| 237 | `scrollThroughTabs` | MATCHED | VERIFIED (seat + source): the default is off; configured switching in a filtered tab list skips nonmatches. |
| 246 | `autoMenuMultiSel` | MATCHED | VERIFIED (seat + source): a right-button sweep opens the selected rows' menu on release by default, and the preference can suppress it. |
| 247 | `multipleMiddleClose` | MATCHED | VERIFIED (seat + unit): optional middle sweep closes the swept rows on release; a single click uses the prior selection together with the clicked row. The option defaults to off. |
| 252 | `tabDoubleClick` | PARTIAL | VERIFIED (seat + source): defaults to `none`; the cookie action clears the matching host record in the current session. It does not implement Sidebery's domain and first-party-domain lookup. |
| 256 | `shiftSelAct` | MATCHED | VERIFIED (source): the default seeds a new range from the active row without changing the active page; the preference can turn seeding off. |
| 257 | `ctrlSelAct` | MATCHED | VERIFIED (seat + unit): a new Ctrl selection includes the active row by default without activating the clicked row; the preference can turn seeding off. |
| 260–261 | `tabLongLeftClick`, `tabLongRightClick` | PARTIAL | VERIFIED (source): both default to `none` and offer cookie clearing through the same host-record action as row 252. Domain and first-party-domain lookup remain different. |
| 263 | `tabPinnedMiddleClick` | MATCHED | VERIFIED (seat + source): discard is the default. Configured duplication creates an unpinned copy in the active tab panel with its own back history. |
| 274 | `newTabMiddleClickAction` | MATCHED | VERIFIED (seat + source): the default opens a child; configured reopen uses selected tabs and their folded descendants and applies the button's URL or container. |
| 425 | `activate` | MATCHED | VERIFIED (seat + source): Alt+Space dispatches to the shown selection; tabs, bookmarks, History, search results, and selected nav panels have activation paths. |
| 426 | `reset_selection` | MATCHED | VERIFIED (seat + source): Alt+R clears the selection first, then clears the query or preview when nothing is selected. |
| 427–428 | `loop_panels_forwards`, `loop_panels_backwards` | PARTIAL | VERIFIED (source): both wrap and include named auxiliary panels. The all-panel path uses native layout order, not Sidebery's configured nav order and hidden-picker placement. |
| 429–430 | `next_panel`, `prev_panel` | PARTIAL | VERIFIED (seat + source): Alt+Period and Alt+Comma step without wrapping and include auxiliary panels. Hidden positions still use native layout order. |
| 435 | `rm_tab_on_panel` | MATCHED | VERIFIED (source): routes selected bookmarks through the bookmark delete flow and closes tab targets in the shown tab scope. |
| 439–440 | `sel_next_panel`, `sel_prev_panel` | PARTIAL | VERIFIED (source): the selection follows visible nav order and includes auxiliary panels. It does not step through hidden or overflow picker entries. |
| 441 | `select_all` | PARTIAL | VERIFIED (seat + source): selects tab and bookmark search matches and panel tabs. Unfiltered bookmark selection covers visible rows, not the entire tree below folded folders. |
| 442–443 | `up`, `down` | MATCHED | VERIFIED (seat + source): navigate in current view order, including matching rows and History visits. Alt+Up and Alt+Down remain the default chords. |
| 444–445 | `up_shift`, `down_shift` | MATCHED | VERIFIED (source): extend from a selection anchor in tabs, bookmarks, or History, including filtered order. Alt+Shift+Up and Alt+Shift+Down remain the default chords. |
| 448 | `lock_selection` | PARTIAL | VERIFIED (source): retains the tab selection on plain tab clicks; does not lock bookmark, History, or nav item selections. |
| 449 | `menu` | MATCHED | VERIFIED (seat + source): the selected tab, bookmark, History visit, or named panel routes to its menu; filtered tab and History result menus were exercised. |
| 465–466 | `move_tabs_up`, `move_tabs_down` | PARTIAL | VERIFIED (unit + seat + source): tested cross-level moves carry the selected roots in order. At the pinned boundary, the native path repositions rows individually rather than moving the entire selection in one pin or unpin operation. |
| 467 | `tabs_indent` | MATCHED | VERIFIED (unit): adjacent selected siblings move under the previous sibling together, with their descendants intact. |
| 468 | `tabs_outdent` | MATCHED | VERIFIED (unit): selected siblings move out one level in order, with their descendants intact. |
| 471–480 | `switch_to_panel_0` through `switch_to_panel_9` | MATCHED | VERIFIED (seat + source): all slots share a stable-ID resolver for tab, Bookmark, and History panels. The seat used a generated tab panel and a named History panel. |
| 496–505 | `switch_to_unpinned_tab_0` through `switch_to_unpinned_tab_9` | MATCHED | VERIFIED (seat + source): all slots use the full unpinned list, including folded descendants. The seat activated one hidden child by number. |
| 506–515 | `switch_to_tab_0` through `switch_to_tab_9` | PARTIAL | VERIFIED (seat + source): all slots include folded descendants and exclude the default global pins; the seat proved slot 0 with a pinned tile. Native targeting does not count panel-local pins as Sidebery can. |
| 516 | `switch_to_last_tab` | MATCHED | VERIFIED (source): the command uses the last unpinned tab in native panel order, including hidden descendants. |
| 519 | `scroll_to_active_panel_top` | MATCHED | VERIFIED (source): routes to the shown tab, bookmark, or History list, including filtered lists. |
| 520 | `scroll_to_active_panel_bottom` | PARTIAL | VERIFIED (source): reaches the bottom of the shown tab or bookmark list, or the bottom of the loaded History page. It does not jump directly to the oldest unloaded visit. |
| 521 | `duplicate_tabs` | MATCHED | VERIFIED (seat + source): copies back/forward history to a new tab and activates a single loaded copy. Selected folded descendants attach to their copied ancestor in the native tree. |
| 524–525 | `group_tabs`, `group_tabs_act` | PARTIAL | VERIFIED (source): groups the targets in a native group tab, with optional activation. It does not derive Sidebery's group title or expose its group configuration. |
| 540 | `open_panel_config` | MATCHED | VERIFIED (seat + source): opens the editor for the current or selected stable panel ID; the seat exercised a generated tab panel and named History panel. |
| 541 | `copy_title` | MATCHED | VERIFIED (seat + source): copies titles of selected shown tabs or bookmarks through the shared clipboard format settings. |
| 542 | `copy_url` | MATCHED | VERIFIED (source): copies URLs of selected shown tabs or bookmarks through the shared clipboard format settings. |
| 543–547 | `copy_tmplt_0` through `copy_tmplt_4` | MATCHED | VERIFIED (seat + source): all slots use the same ordered templates, bullets, and indentation as the menus. An empty slot does nothing. The seat copied two bookmark results with a named template. |
| 548 | `open_bookmarks_sub_panel` | MATCHED | VERIFIED (seat + source): opens the current tab panel's linked scope, walks up that scope, and closes the subpanel at the top. |
| 601 | Tab selection | MATCHED | VERIFIED (seat + source): Ctrl and Shift selection, folded-branch targeting, right-button range selection, and the default selection count use the shown tab scope. |
