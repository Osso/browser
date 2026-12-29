# Sidebery W2e coverage

This table records the W2e rows from the supplied Sidebery inventory. It does not include settings outside mouse, navigation clicks, or keybindings. The [browser spec](../../specs/browser.md#sidebar-mouse-and-shortcuts) describes the browser contract.

**Status:** MATCHED = browser behavior and Linux default match the row; PARTIAL = a native implementation exists but differs or has an unavailable option; DEFERRED = owned by another branch or dependent on work outside W2e; EXCLUDED = no native equivalent requested. **Proof:** Seat = private graphical check; Unit = Rust behavior test; Code = source inspection only. A Seat or Unit label covers the tested scenario, not every setting permutation.

## Mouse

| Inventory row | Sidebery default | New status | Proof or gap |
| --- | --- | --- | --- |
| `hScrollAction` | `'none'` | MATCHED | Seat |
| `onePanelSwitchPerScroll` | `false` | MATCHED | Seat |
| `wheelAccumulationX` | `true` | MATCHED | Unit |
| `wheelAccumulationY` | `true` | MATCHED | Unit |
| `navSwitchPanelsDelay` | `128` | MATCHED | Seat |
| `scrollThroughTabs` | `'none'` | PARTIAL | Seat. All five modes exist. A filtered or previewed sidebar keeps ordinary scrolling instead of cycling its filtered results. |
| `scrollThroughTabsGlobPinIsolate` | `false` | MATCHED | Code |
| `scrollThroughVisibleTabs` | `true` | MATCHED | Code |
| `scrollThroughTabsSkipDiscarded` | `true` | MATCHED | Code |
| `scrollThroughTabsExceptOverflow` | `true` | MATCHED | Code |
| `scrollThroughTabsCyclic` | `false` | MATCHED | Unit |
| `scrollThroughTabsScrollArea` | `0` | MATCHED | Code |
| `scrollThroughTabsPreselAct` | `false` | MATCHED | Code |
| `scrollThroughTabsPreselDelay` | `0` | MATCHED | Code |
| `autoMenuMultiSel` | `true` | DEFERRED | Outside W2e. Existing mouse selection or bookmark behavior is unchanged by W2e. |
| `multipleMiddleClose` | `false` | PARTIAL | Seat. Sweeps visible rows and commits on release. It does not combine the sweep with an existing multi-selection. |
| `longClickDelay` | `500` | MATCHED | Seat |
| `wheelThreshold` | `false` | MATCHED | Unit |
| `wheelThresholdX` | `10` | MATCHED | Unit |
| `wheelThresholdY` | `60` | MATCHED | Unit |
| `tabDoubleClick` | `'none'` | PARTIAL | Code. The cookie-clear action is not available. |
| `tabsSecondClickActPrev` | `false` | MATCHED | Code |
| `tabsSecondClickActPrevPanelOnly` | `false` | MATCHED | Code |
| `tabsSecondClickActPrevNoUnload` | `true` | MATCHED | Code |
| `shiftSelAct` | `true` | DEFERRED | Outside W2e. Existing mouse selection or bookmark behavior is unchanged by W2e. |
| `ctrlSelAct` | `true` | DEFERRED | Outside W2e. Existing mouse selection or bookmark behavior is unchanged by W2e. |
| `activateOnMouseUp` | `true` | MATCHED | Code |
| `tabCloseOnMouseUp` | `true` | MATCHED | Code |
| `tabLongLeftClick` | `'none'` | PARTIAL | Code. The cookie-clear action is not available. |
| `tabLongRightClick` | `'none'` | PARTIAL | Seat. The cookie-clear action is not available. |
| `tabMiddleClick` | `'close'` | MATCHED | Code |
| `tabPinnedMiddleClick` | `'discard'` | PARTIAL | Code. Discard is the default. Pinned duplicates use the native menu operation rather than Firefox session duplication. |
| `tabMiddleClickCtrl` | `'discard'` | MATCHED | Code |
| `tabMiddleClickShift` | `'duplicate'` | MATCHED | Code |
| `tabCloseMiddleClick` | `'close'` | MATCHED | Code |
| `tabsPanelLeftClickAction` | `'none'` | MATCHED | Code |
| `tabsPanelLeftClickTabPos` | `'general'` | MATCHED | Code |
| `tabsPanelDoubleClickAction` | `'tab'` | MATCHED | Seat |
| `tabsPanelDoubleClickTabPos` | `'general'` | MATCHED | Seat |
| `tabsPanelRightClickAction` | `'menu'` | MATCHED | Code |
| `tabsPanelMiddleClickAction` | `'tab'` | MATCHED | Seat |
| `tabsPanelMiddleClickTabPos` | `'general'` | MATCHED | Seat |
| `newTabMiddleClickAction` | `'new_child'` | PARTIAL | Code. Child opening is supported. Reopen applies the clicked button to the active tab, but not to selected tabs or its full folded branch. |
| `bookmarksLeftClickAction` | `'open_in_act'` | DEFERRED | Outside W2e. Existing mouse selection or bookmark behavior is unchanged by W2e. |
| `bookmarksLeftClickActivate` | `false` | DEFERRED | Outside W2e. Existing mouse selection or bookmark behavior is unchanged by W2e. |
| `bookmarksLeftClickPos` | `'default'` | DEFERRED | Outside W2e. Existing mouse selection or bookmark behavior is unchanged by W2e. |
| `bookmarksMidClickAction` | `'open_in_new'` | DEFERRED | Outside W2e. Existing mouse selection or bookmark behavior is unchanged by W2e. |
| `bookmarksMidClickActivate` | `false` | DEFERRED | Outside W2e. Existing mouse selection or bookmark behavior is unchanged by W2e. |
| `bookmarksMidClickRemove` | `false` | DEFERRED | Outside W2e. Existing mouse selection or bookmark behavior is unchanged by W2e. |
| `bookmarksMidClickPos` | `'default'` | DEFERRED | Outside W2e. Existing mouse selection or bookmark behavior is unchanged by W2e. |
| `historyLeftClickAction` | `'open_in_act'` | DEFERRED | Outside W2e. The history click preference is owned by `recent`. |
| `historyLeftClickActivate` | `false` | DEFERRED | Outside W2e. The history click preference is owned by `recent`. |
| `historyLeftClickPos` | `'default'` | DEFERRED | Outside W2e. The history click preference is owned by `recent`. |
| `historyMidClickAction` | `'open_in_new'` | DEFERRED | Outside W2e. The history click preference is owned by `recent`. |
| `historyMidClickActivate` | `false` | DEFERRED | Outside W2e. The history click preference is owned by `recent`. |
| `historyMidClickPos` | `'default'` | DEFERRED | Outside W2e. The history click preference is owned by `recent`. |

## Nav bar

| Inventory row | Sidebery default | New status | Proof or gap |
| --- | --- | --- | --- |
| `navActTabsPanelLeftClickAction` | `'none'` | MATCHED | Code |
| `navActTabsPanelLeftClickTabPos` | `'general'` | MATCHED | Code |
| `navActBookmarksPanelLeftClickAction` | `'none'` | DEFERRED | Outside W2e. Existing mouse selection or bookmark behavior is unchanged by W2e. |
| `navTabsPanelMidClickAction` | `'discard'` | PARTIAL | Code. Discard is the default. Close, close duplicates, hide, and bookmark variants exist. Converting a fixed native tab panel to a bookmarks panel is not available. |
| `navBookmarksPanelMidClickAction` | `'none'` | DEFERRED | Outside W2e. Existing mouse selection or bookmark behavior is unchanged by W2e. |
| `navSwitchPanelsWheel` | `false` | MATCHED | Seat. `sidebar.wheel_switches_panels` keeps the existing key and now defaults to off. |

## Keybindings

| Inventory row | Sidebery default | New status | Proof or gap |
| --- | --- | --- | --- |
| `selectActiveTabFirst` | `true` | MATCHED | Unit |
| `selectCyclic` | `false` | MATCHED | Unit |
| `loopPanelsIgnoreHidden` | `false` | MATCHED | Code |
| `kbNewTabInPanelPos` | `'general'` | MATCHED | Seat |

## Key commands

| Inventory row | Sidebery default | New status | Proof or gap |
| --- | --- | --- | --- |
| `_execute_sidebar_action` | Ctrl+E; mac MacCtrl+E; windows F1 | MATCHED | Seat. Linux default. The separate [macOS app](../../specs/mac.md) has no sidebar toggle. There is no Windows build. |
| `activate` | Alt+Space | PARTIAL | Seat. Acts on native tab/nav selection. Bookmarks, history, and active search results keep their existing dedicated controls. |
| `reset_selection` | Alt+R | PARTIAL | Code. Acts on native tab/nav selection. Bookmarks, history, and active search results keep their existing dedicated controls. |
| `loop_panels_forwards` | Unbound | PARTIAL | Code. Loops over native tab panels only. |
| `loop_panels_backwards` | Unbound | PARTIAL | Code. Loops over native tab panels only. |
| `next_panel` | Alt+Period | PARTIAL | Seat. Linux default runs in the seat. Adjacent navigation runs across native tab panels, not bookmarks/history panels. |
| `prev_panel` | Alt+Comma | PARTIAL | Seat. Linux default runs in the seat. Adjacent navigation runs across native tab panels, not bookmarks/history panels. |
| `new_tab_on_panel` | Ctrl+Space; mac MacCtrl+Space | MATCHED | Seat |
| `new_tab_in_group` | Ctrl+Shift+Space; mac MacCtrl+Shift+Space | MATCHED | Seat |
| `new_tab_as_first_child` | Unbound | MATCHED | Seat |
| `new_tab_as_last_child` | Unbound | MATCHED | Seat |
| `rm_tab_on_panel` | Unbound | PARTIAL | Code. Closes the native tab selection or active tab. Does not delete selected bookmarks. |
| `rm_tabs_above_in_panel` | Unbound | MATCHED | Code |
| `rm_tabs_below_in_panel` | Unbound | MATCHED | Code |
| `rm_tabs_other_in_panel` | Unbound | MATCHED | Code |
| `sel_next_panel` | Unbound | PARTIAL | Code. Selects a tab panel in the nav; bookmarks and history are not in this command’s candidate list. |
| `sel_prev_panel` | Unbound | PARTIAL | Code. Selects a tab panel in the nav; bookmarks and history are not in this command’s candidate list. |
| `select_all` | Unbound | PARTIAL | Code. Selects native tab rows; not every Sidebery sidebar item type. |
| `up` | Alt+Up | PARTIAL | Unit. Acts on native tab/nav selection. Bookmarks, history, and active search results keep their existing dedicated controls. |
| `down` | Alt+Down | PARTIAL | Seat. Acts on native tab/nav selection. Bookmarks, history, and active search results keep their existing dedicated controls. |
| `up_shift` | Alt+Shift+Up | PARTIAL | Unit. Acts on native tab/nav selection. Bookmarks, history, and active search results keep their existing dedicated controls. |
| `down_shift` | Alt+Shift+Down | PARTIAL | Unit. Acts on native tab/nav selection. Bookmarks, history, and active search results keep their existing dedicated controls. |
| `sel_tabs_branch` | Unbound | MATCHED | Code |
| `sel_child_tabs` | Unbound | MATCHED | Code |
| `lock_selection` | Unbound | PARTIAL | Code. Keeps tab selection on plain tab clicks, but does not implement all Sidebery selection-lock interactions. |
| `menu` | Unbound | PARTIAL | Code. Acts on native tab/nav selection. Bookmarks, history, and active search results keep their existing dedicated controls. |
| `unload_tabs` | Unbound | MATCHED | Code |
| `unload_all_tabs_in_panel` | Unbound | MATCHED | Code |
| `unload_other_tabs_in_panel` | Unbound | MATCHED | Code |
| `unload_folded_tabs_in_panel` | Unbound | MATCHED | Code |
| `unload_all_tabs_in_inact_panels` | Unbound | MATCHED | Code |
| `fold_branch` | Unbound | MATCHED | Seat |
| `expand_branch` | Unbound | MATCHED | Seat |
| `toggle_branch` | Unbound | MATCHED | Code |
| `fold_inact_branches` | Unbound | MATCHED | Unit |
| `activate_prev_active_tab` | Unbound | MATCHED | Seat |
| `activate_next_active_tab` | Unbound | MATCHED | Unit |
| `activate_panel_prev_active_tab` | Unbound | MATCHED | Code |
| `activate_panel_next_active_tab` | Unbound | MATCHED | Code |
| `activate_prev_active_tab_c` | Unbound | MATCHED | Unit |
| `move_tab_to_active` | Unbound | MATCHED | Code |
| `move_tabs_up` | Unbound | PARTIAL | Seat. Moves sibling branches and crosses the pinned boundary. Not all Sidebery cross-level or multi-selection placement rules are reproduced. |
| `move_tabs_down` | Unbound | PARTIAL | Unit. Moves sibling branches or outdents when the next sibling does not exist. Not all Sidebery cross-level or multi-selection placement rules are reproduced. |
| `tabs_indent` | Unbound | PARTIAL | Unit. Uses the preceding sibling and carries the subtree. Selected-sibling alignment does not reproduce every Sidebery case. |
| `tabs_outdent` | Unbound | PARTIAL | Unit. Moves branches after their parent and preserves their descendants. Selected-sibling alignment is not exact. |
| `create_snapshot` | Unbound | EXCLUDED | Saved snapshots were removed on 2026-12-11. |
| `open_snap_viewer` | Unbound | EXCLUDED | Saved snapshots were removed on 2026-12-11. |
| `switch_to_panel_0` | Unbound | MATCHED | Code |
| `switch_to_panel_1` | Unbound | MATCHED | Code |
| `switch_to_panel_2` | Unbound | MATCHED | Code |
| `switch_to_panel_3` | Unbound | MATCHED | Code |
| `switch_to_panel_4` | Unbound | PARTIAL | Code. Assignable; the current browser has only tab panel indexes 0–3, so this slot has no target. |
| `switch_to_panel_5` | Unbound | PARTIAL | Code. Assignable; the current browser has only tab panel indexes 0–3, so this slot has no target. |
| `switch_to_panel_6` | Unbound | PARTIAL | Code. Assignable; the current browser has only tab panel indexes 0–3, so this slot has no target. |
| `switch_to_panel_7` | Unbound | PARTIAL | Code. Assignable; the current browser has only tab panel indexes 0–3, so this slot has no target. |
| `switch_to_panel_8` | Unbound | PARTIAL | Code. Assignable; the current browser has only tab panel indexes 0–3, so this slot has no target. |
| `switch_to_panel_9` | Unbound | PARTIAL | Code. Assignable; the current browser has only tab panel indexes 0–3, so this slot has no target. |
| `switch_to_prev_panel` | Unbound | MATCHED | Code |
| `move_tabs_to_panel_0` | Unbound | MATCHED | Code |
| `move_tabs_to_panel_1` | Unbound | MATCHED | Code |
| `move_tabs_to_panel_2` | Unbound | MATCHED | Code |
| `move_tabs_to_panel_3` | Unbound | MATCHED | Code |
| `move_tabs_to_panel_4` | Unbound | PARTIAL | Code. Assignable; the current browser has only tab panel indexes 0–3, so this slot has no target. |
| `move_tabs_to_panel_5` | Unbound | PARTIAL | Code. Assignable; the current browser has only tab panel indexes 0–3, so this slot has no target. |
| `move_tabs_to_panel_6` | Unbound | PARTIAL | Code. Assignable; the current browser has only tab panel indexes 0–3, so this slot has no target. |
| `move_tabs_to_panel_7` | Unbound | PARTIAL | Code. Assignable; the current browser has only tab panel indexes 0–3, so this slot has no target. |
| `move_tabs_to_panel_8` | Unbound | PARTIAL | Code. Assignable; the current browser has only tab panel indexes 0–3, so this slot has no target. |
| `move_tabs_to_panel_9` | Unbound | PARTIAL | Code. Assignable; the current browser has only tab panel indexes 0–3, so this slot has no target. |
| `move_tabs_to_panel_start` | Unbound | MATCHED | Code |
| `move_tabs_to_panel_end` | Unbound | MATCHED | Code |
| `search` | Unbound | MATCHED | Seat |
| `switch_to_parent_tab` | Unbound | MATCHED | Seat |
| `switch_to_unpinned_tab_0` | Unbound | MATCHED | Code |
| `switch_to_unpinned_tab_1` | Unbound | MATCHED | Code |
| `switch_to_unpinned_tab_2` | Unbound | MATCHED | Code |
| `switch_to_unpinned_tab_3` | Unbound | MATCHED | Code |
| `switch_to_unpinned_tab_4` | Unbound | MATCHED | Code |
| `switch_to_unpinned_tab_5` | Unbound | MATCHED | Code |
| `switch_to_unpinned_tab_6` | Unbound | MATCHED | Code |
| `switch_to_unpinned_tab_7` | Unbound | MATCHED | Code |
| `switch_to_unpinned_tab_8` | Unbound | MATCHED | Code |
| `switch_to_unpinned_tab_9` | Unbound | MATCHED | Code |
| `switch_to_tab_0` | Unbound | MATCHED | Code |
| `switch_to_tab_1` | Unbound | MATCHED | Code |
| `switch_to_tab_2` | Unbound | MATCHED | Code |
| `switch_to_tab_3` | Unbound | MATCHED | Code |
| `switch_to_tab_4` | Unbound | MATCHED | Code |
| `switch_to_tab_5` | Unbound | MATCHED | Code |
| `switch_to_tab_6` | Unbound | MATCHED | Code |
| `switch_to_tab_7` | Unbound | MATCHED | Code |
| `switch_to_tab_8` | Unbound | MATCHED | Code |
| `switch_to_tab_9` | Unbound | MATCHED | Code |
| `switch_to_last_tab` | Unbound | MATCHED | Code |
| `switch_to_next_tab` | Unbound | MATCHED | Code |
| `switch_to_prev_tab` | Unbound | MATCHED | Code |
| `scroll_to_active_panel_top` | Unbound | PARTIAL | Code. Operates on the native unfiltered tab list. |
| `scroll_to_active_panel_bottom` | Unbound | PARTIAL | Code. Operates on the native unfiltered tab list. |
| `duplicate_tabs` | Unbound | PARTIAL | Code. Duplicates position, URL, and container with the native menu action. It does not copy Firefox navigation history, duplicate every folded descendant, or activate a single duplicate automatically. |
| `pin_tabs` | Unbound | MATCHED | Code |
| `hide_act_panel` | Unbound | MATCHED | Code |
| `group_tabs` | Unbound | PARTIAL | Code. Uses the native tab-group page and does not reconstruct Firefox group metadata. |
| `group_tabs_act` | Unbound | PARTIAL | Code. Uses the native tab-group page and does not reconstruct Firefox group metadata. |
| `flatten_tabs` | Unbound | MATCHED | Code |
| `edit_title` | Unbound | MATCHED | Code |
| `sort_tabs_by_title_asc` | Unbound | MATCHED | Code |
| `sort_tabs_by_title_des` | Unbound | MATCHED | Code |
| `sort_tabs_by_url_asc` | Unbound | MATCHED | Code |
| `sort_tabs_by_url_des` | Unbound | MATCHED | Code |
| `sort_tabs_by_time_asc` | Unbound | MATCHED | Code |
| `sort_tabs_by_time_des` | Unbound | MATCHED | Code |
| `sort_panel_tabs_by_title_asc` | Unbound | MATCHED | Code |
| `sort_panel_tabs_by_title_des` | Unbound | MATCHED | Code |
| `sort_panel_tabs_by_url_asc` | Unbound | MATCHED | Code |
| `sort_panel_tabs_by_url_des` | Unbound | MATCHED | Code |
| `sort_panel_tabs_by_time_asc` | Unbound | MATCHED | Code |
| `sort_panel_tabs_by_time_des` | Unbound | MATCHED | Code |
| `open_panel_config` | Unbound | PARTIAL | Code. Opens the active panel’s existing container setting in about:config, not a panel-management editor. |
| `copy_title` | Unbound | PARTIAL | Code. Copies native tab titles, not selected bookmark titles. |
| `copy_url` | Unbound | PARTIAL | Code. Copies native tab URLs, not selected bookmark URLs. |
| `copy_tmplt_0` | Unbound | PARTIAL | Code. Uses named native tab templates (`%U`, `%T`, `%CT`). Bookmark selections and the Sidebery tree-indent/bullet preferences are not supported. Unconfigured slots do not copy. |
| `copy_tmplt_1` | Unbound | PARTIAL | Code. Uses named native tab templates (`%U`, `%T`, `%CT`). Bookmark selections and the Sidebery tree-indent/bullet preferences are not supported. Unconfigured slots do not copy. |
| `copy_tmplt_2` | Unbound | PARTIAL | Code. Uses named native tab templates (`%U`, `%T`, `%CT`). Bookmark selections and the Sidebery tree-indent/bullet preferences are not supported. Unconfigured slots do not copy. |
| `copy_tmplt_3` | Unbound | PARTIAL | Code. Uses named native tab templates (`%U`, `%T`, `%CT`). Bookmark selections and the Sidebery tree-indent/bullet preferences are not supported. Unconfigured slots do not copy. |
| `copy_tmplt_4` | Unbound | PARTIAL | Code. Uses named native tab templates (`%U`, `%T`, `%CT`). Bookmark selections and the Sidebery tree-indent/bullet preferences are not supported. Unconfigured slots do not copy. |
| `open_bookmarks_sub_panel` | Unbound | PARTIAL | Code. Opens the native bookmarks sidebar, not a per-tab-panel bookmarks subpanel. |
| `open_sync_popup` | Unbound | EXCLUDED | Outside W2e. Snapshot or extension sync integration. |
| Shortcut settings: assign/edit, duplicate and syntax validation, reset | Manifest-suggested chords only by default; remaining commands assignable | MATCHED | Seat + Unit. Rebind, unbind, reset, and validate compatible Linux chords. Values persist in prefs.toml. |
| Sync import/export of custom keybindings | `syncSaveKeybindings = false` | EXCLUDED | Outside W2e. Snapshot or extension sync integration. |
