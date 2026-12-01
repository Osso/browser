# Sidebery slice 4: Tab operations, menu editor and transfer

Scope: all 85 IDs in the supplied slice 4 inventory. The initial browser baseline was `443b8f2`; the branch was rebased onto Wave 3 master `595f5ab`. The Sidebery source revision was `042f38b7`. The [browser spec](../../specs/browser.md#tab-menu-and-selection) states the native contract.

**Status:** Matched = the native contract matches this row; Partial = a native equivalent exists with a listed difference; Missing = the browser lacks the required feature; Blocked = the current platform interface lacks a required operation; Excluded = outside the agreed scope. **Baseline** records the original slice's Missing (`M`) or Partial (`P`) classification, with one correction (`✓`). **Seat** and **Unit** label verified behavior in the named scenario. **Source** labels verified implementation facts, not runtime proof for every setting or menu variant. A gap inferred from an interface or dependency is limited to that interface or dependency.

Result: 66 matched, 10 partial, 6 blocked, 2 missing, and 1 excluded.

`Menu` means `scripts/tab_menu_check.py` in the private cage/niri seat. All 17 menu cases passed, including `unload` (two independent menu Undos), `undo_history` (Back and Forward), `tear_off`, `folded_unload`, `selected_drag`, and `scale`. The Rust tests passed 206/206. Private-seat sidebar (11/11), windows, smoke (41/41), search (60/60), and appearance (13/13) also passed. Proof logs and screenshots were saved to `/tmp/w3-tabs-final-proof/`; the last `selected_drag` proof is under `selected-drag-final/`, and the last `folded_unload` proof is under `selected-fold-final/`.

## Menus and transfer (22 rows)

| ID | Sidebery row | Baseline | Status | Evidence or gap |
| ---: | --- | :---: | --- | --- |
| 22 | `copyTemplates` | P | Matched | Seat: `Menu/custom_layout` copies Markdown from the picker. Source: tab menu, bookmark menu and shortcut use `sidebar.copy_templates`. |
| 27 | `ctxMenuNative` | P | Blocked | Seat: `Menu/rows` uses the matching default custom menu. Source: GPUI 0.1.19 exposes application menus and `Window::show_window_menu` (compositor window controls), not an arbitrary native sidebar context menu; Sidebery `services/menu.fg.ts:162` uses Firefox extension menus. |
| 28 | `ctxMenuRenderInact` | P | Matched | Unit: `customized_menu_orders_actions_and_hides_unavailable_rows`. Source: `menu.show_disabled` defaults to true for the tab menus. |
| 29 | `ctxMenuRenderIcons` | P | Matched | Source: `menu.show_icons` defaults to true and controls tool icons and swatches in `browser/tab_menu.rs` and `browser/tab_menu/layout.rs`. Seat: the default tool strip works in `Menu/rows`. The off setting has no independent seat proof. |
| 30 | `ctxMenuIgnoreContainers` | M | Matched | Unit: `container_names_match_exactly_unless_the_rule_is_a_pattern`. Source: rules filter container destinations in tab menus; they do not delete containers. |
| 31 | Menu editor for four menu types | M | Partial | Seat: `Menu/custom_layout`; unit: invalid layout does not replace defaults. Tab and tab-panel menus accept ordered IDs, named submenus, separators and reset in `about:config`. No visual menu editor or bookmark/bookmark-panel layout hook. |
| 68 | `dndOutside` | M | Partial | Seat: `Menu/tear_off` releases over the source page and opens a new window. Data mode cancels rather than exports. Release outside the source window is not verified. See native transfer limits below. |
| 69 | `dndOutsideThresholdTimeout` | M | Matched | Seat: `Menu/tear_off` checks short versus long drag over the source page. Source: `tabs.dnd_outside_delay` defaults to 350 ms. This does not prove out-of-window drops (68). |
| 70 | `dndActTabFromLink` | M | Blocked | Source: GPUI's incoming drag interface is `FileDropEvent` with `ExternalPaths`; no sidebar link payload. Landed history-row drag is internal and does not exercise this feature. |
| 71 | `dndActSearchTab` | M | Blocked | Source: the pinned GPUI stack does not deliver dropped plain text to the sidebar. Clipboard paste is separate (345, 375). |
| 72 | `dndMoveTabs` | M | Blocked | Source: GPUI's native payload is file-only. In-window drag moves branches; the menu moves live views between same-profile windows (Seat: `windows_check.py`). No cross-window tab drop or copy/move toggle. Cross-profile transfer is excluded. |
| 73 | `dndMoveBookmarks` | M | Blocked | Source: in-window bookmark drag exists, but the native transport has no bookmark payload, cross-window drop or copy/move toggle. Cross-profile transfer is excluded. |
| 75 | Selected tab/branch drag and structured payload | P | Partial | Seat: `Menu/selected_drag` moves two selected roots as a block and shows the hidden child in the preview. `DraggedTab` carries local IDs; it does not serialize title, URL, tree or container data for another window. |
| 79 | Link/text/native tab import and URL export | M | Blocked | Source: GPUI's Wayland backend accepts file paths and exports files. There is no app-defined tab, URL or text transport in this interface. See native transfer limits below. |
| 80 | Window/profile transfer and tear-off | P | Partial | Seat: `Menu/tear_off` and `windows_check.py`. Same-profile menu moves and a source-page tear-off work. No cross-window drag or external copy policy; cross-profile transfer is excluded. |
| 81 | Nested/selected drag preview | P | Matched | Seat: `Menu/selected_drag`, `selected-drag-preview.png` shows three tabs, with `Birch` indented under `Atlas`. Source: the preview shows up to five rows and the full count. |
| 82 | Pin-grid reordering and positional drop | P | Matched | Seat: `Menu/pinned_slots`. Unit: `positional_pin_drop_moves_tiles_and_keeps_unpinned_children`. |
| 311 | Reopen submenu | P | Partial | Seat: `Menu/containers` reopens in Work, No container and a new container. Opposite-privacy windows are missing (312, 313). |
| 312 | Reopen in new opposite-privacy window | M | Missing | Source: `services/menu.fg.options.tabs.ts:108–117` asks for the opposite privacy kind. The browser has no private-window type with isolated session and no history recording; WPE can create ephemeral sessions. A same-profile new window is not this feature. |
| 313 | Reopen in existing opposite-privacy window | M | Missing | Source: `services/menu.fg.options.tabs.ts:121–125` filters by opposite privacy kind. The browser lacks the window type and eligible destinations. |
| 315 | Reopen in new container | M | Matched | Seat: `Menu/containers` creates Reading and observes `ContainerChanged` to that new ID for the same tab. |
| 347 | `clearCookies` | M | Partial | Seat: `Menu/custom_layout` clears the current session cookie and a reload observes no cookie. Source: WebKit action removes exact-host cookie records; Sidebery also looks up registrable-domain and first-party-domain cookies (`services/tabs.fg.ts:1478–1535`). No general site-storage clearing is claimed. |

## Tab, panel and shortcut operations (63 rows)

| ID | Sidebery row | Baseline | Status | Evidence or gap |
| ---: | --- | :---: | --- | --- |
| 56 | `groupLayout` | P | Matched | Seat: `Menu/tree` opens a child from the default grid. Source: `tabs.group_layout` also accepts `list`. |
| 99 | `switchPanelAfterSwitchingTab` | P | Matched | Unit: `mouse_leave_policy_defers_only_while_the_pointer_is_in_the_sidebar`. Source: immediate/leave/never selection in `tab_visibility.rs`; default is immediate. |
| 100 | `scrollPanelAfterSwitchingTab` | P | Matched | Unit: `mouse_leave_policy_defers_only_while_the_pointer_is_in_the_sidebar`. Source: `tab_visibility.rs` applies the timing to regular-row scrolling. |
| 112 | `tabsReloadLimit` | M | Matched | Seat: `Menu/reload_limit` keeps simultaneous requests at one with the test limit. Unit: `reload_slots_wait_for_completion_and_do_not_duplicate_requests`. Default is five. |
| 113 | `tabsReloadLimitNotif` | M | Matched | Seat: `Menu/reload_limit` shows progress and Stop; Stop prevents pending requests from starting. Source: the notice has a default-on toggle. |
| 116 | `tabsPanelSwitchActMove` | P | Matched | Seat: `Menu/move_active` keeps the source panel visible while Cedar remains active. Source: `tabs.follow_active_after_move` can opt in to follow. |
| 122 | `tabSwitchDelay` | P | Partial | Source: `tabs.switch_delay` limits direct relative wheel activation in `mouse/wheel.rs`. Relative shortcuts and wheel preselection are not covered by that limit. No timed seat proof. |
| 123 | `forceDiscard` | P | Partial | Seat: `Menu/unload` retires WebKit views and restores on selection. Source: there is no optional two-pass `beforeunload` retry; the Firefox extension script-injection mechanism in `services/tabs.fg.ts:1166–1183` is excluded. |
| 124 | `tabUpdDelay` | P | Partial | Source: `tab_updates.rs` coalesces title, favicon and audio at a configurable 150 ms, with navigation/load flushes. Sidebery applies the first change immediately and buffers later changes to a fixed deadline (`services/tabs.fg.handlers.ts:1080–1100`); native code uses a quiet period. |
| 138 | `pinnedTabsPosition` | P | Matched | Seat: `Menu/pinned_slots` checks the default top mode. Unit: `panel_pins_keep_global_order_but_omit_other_panels`. Source: `sidebar/pinned.rs` also has panel, left and right modes. |
| 139 | `pinnedTabsList` | P | Matched | Seat: `Menu/pinned_slots` checks default tiles. Source: `sidebar/pinned.rs` renders titles in top and per-panel list modes. The non-default list has no seat proof. |
| 140 | `pinnedAutoGroup` | M | Partial | Source: `group_pinned_opener` groups page-opened tabs with a pinned opener in the current window/panel. The opener-to-group mapping is not persisted across restart. |
| 141 | `pinnedNoUnload` | M | Matched | Unit: `pin_protection_distinguishes_explicit_and_bulk_unload`. Source: default is false. |
| 142 | `pinnedNoUnloadExplicit` | M | Matched | Unit: `pin_protection_distinguishes_explicit_and_bulk_unload`. Source: default is true and applies only if pin protection is enabled. Seat: `Menu/unload` checks the default unprotected behavior. |
| 143 | `pinnedForcedDiscard` | M | Excluded | Source: Sidebery `services/tabs.bg.ts:62–69` applies a Firefox session-restore bug workaround. Native restore already starts saved inactive rows without live views (`previous_session.rs`). No Firefox workaround toggle. |
| 155 | `discardFolded` | M | Matched | Seat: `Menu/folded_unload` observes Birch hide, retire, unfold and load again. Source: default is off. |
| 156 | `discardFoldedDelay` | M | Matched | Seat: `Menu/folded_unload` uses 250 ms. Unit: `fold_unload_timers_interpret_the_configured_unit`; source default is zero. |
| 157 | `discardFoldedDelayUnit` | M | Matched | Unit: `fold_unload_timers_interpret_the_configured_unit`. Source: seconds default; minutes and milliseconds also work. |
| 164 | `showNewGroupConf` | M | Matched | Seat: `Menu/tree` cancels and confirms the default prompt. Source: `tab_group.rs` persists Don't ask again on Create. |
| 302 | Tab menu `undoRmTab` | P | Matched | Seat: `Menu/unload` restores one tab per menu Undo; `Menu/undo_history` restores the entry and both navigation directions. Close-notice Undo and built-in Ctrl+Shift+T remain grouped. |
| 318 | Sort submenu | P | Matched | Seat: `Menu/tree` sorts siblings. Source: `browser/tab_menu/sorting.rs` provides Sort tree and all six sort actions. |
| 319 | Tree sort, title ascending | M | Matched | Unit: `tree_sort_orders_folded_descendants_numerically_without_moving_other_roots`. |
| 320 | Tree sort, title descending | M | Matched | Unit: folded tree sort; source: the descending row reverses the title comparator. |
| 321 | Tree sort, URL ascending | M | Matched | Unit: reversed-host/numeric-path comparator and folded-tree placement. Source: the tree row combines those paths. |
| 322 | Tree sort, URL descending | M | Matched | Unit: reversed-host/numeric-path comparator and folded-tree placement. Source: the descending row reverses the URL comparator. |
| 323 | Tree sort, access time ascending | M | Matched | Unit: folded tree placement. Source: the Oldest row compares `TabState.accessed`. |
| 324 | Tree sort, access time descending | M | Matched | Unit: folded tree placement. Source: the Newest row reverses the access-time comparator. |
| 325 | Tab sort, title ascending | P | Matched | Seat: `Menu/tree`; unit: `numeric_collation_uses_the_selected_locale`. Source: Alt-click selects the recursive path. |
| 326 | Tab sort, title descending | P | Matched | Unit: locale comparator. Source: descending title comparator and Alt-click recursion are wired. |
| 327 | Tab sort, URL ascending | P | Matched | Unit: `url_sort_groups_by_reversed_host_then_sorts_paths_numerically`. Source: Alt-click recursion is wired. |
| 328 | Tab sort, URL descending | P | Matched | Unit: reversed-host comparator. Source: descending URL comparator and Alt-click recursion are wired. |
| 329 | Tab sort, access time ascending | P | Matched | Source: Oldest row uses the access-time comparator. Alt-click routes to recursive sort; no dedicated seat case. |
| 330 | Tab sort, access time descending | P | Matched | Source: Newest row reverses the access-time comparator. Alt-click routes to recursive sort; no dedicated seat case. |
| 332 | Duplicate | P | Matched | Seat: `Menu/undo_history` verifies the duplicate's Back and Forward. Source: `commands/duplicate.rs` copies fold state and passes saved history for lazy tabs. No dedicated folded-duplicate seat case. |
| 337 | Group | P | Matched | Seat: `Menu/tree` verifies cancel, creation and a group-page child destination. |
| 342 | Optional unload others | P | Matched | Source: `tab_menu/operations.rs` registers `unload_others` and invokes the shared unload path on other tabs. Seat: `Menu/unload` proves view retirement, not this optional row. |
| 343 | Optional selected-tab dedupe | P | Matched | Source: `tab_menu/operations.rs` registers `dedupe` for the selection and passes it to the same exact-URL helper. Seat: `Menu/panel` proves the shared dedupe behavior on a panel. |
| 344 | Optional copy templates | P | Matched | Seat: `Menu/custom_layout` copies the Markdown template from a nested menu. |
| 345 | Optional tab-menu paste | M | Matched | Seat: `Menu/custom_layout` pastes from the clipboard. Unit: `clipboard_tabs_accept_link_templates_and_preserve_indentation`. |
| 348 | Optional close descendants | M | Matched | Source: `tab_menu/operations.rs` resolves descendant IDs and excludes their selected root. No dedicated seat proof for the optional row. |
| 349 | Optional close branch | M | Matched | Source: `tab_menu/operations.rs` invokes the shared close-branch path. Seat: `Menu/branch_close` exercises that path through the close control. |
| 350 | Optional close above | P | Matched | Unit: `menu_close_ranges_use_outer_selected_rows_and_exclude_pins` verifies the upper selection boundary. |
| 351 | Optional close below | P | Matched | Unit: `menu_close_ranges_use_outer_selected_rows_and_exclude_pins` verifies the lower selection boundary. |
| 352 | Optional close other tabs | P | Matched | Source: `tab_menu/operations.rs` resolves unselected regular tabs in the panel. No dedicated seat proof. |
| 353 | Panel menu `undoRmTab` | P | Matched | Seat: `Menu/panel` restores one closed tab. Source: shared menu command; the Back/Forward path is exercised from the tab menu (302). |
| 355 | Panel bulk reload | P | Matched | Seat: `Menu/panel` and `Menu/reload_limit`. Source: panel reload includes hidden descendants in the bounded queue. |
| 358 | Panel sort, title ascending | P | Matched | Seat: `Menu/panel` checks the operation. Unit: numeric locale collation. |
| 359 | Panel sort, title descending | P | Matched | Source: panel's descending title action uses the shared numeric comparator. Unit: locale comparator. |
| 360 | Panel sort, URL ascending | P | Matched | Source: panel's ascending URL action uses the shared reversed-host/path comparator. Unit: URL comparator. |
| 361 | Panel sort, URL descending | P | Matched | Source: panel's descending URL action reverses the shared comparator. Unit: URL comparator. |
| 366 | Panel close duplicates | ✓ | Matched | Seat: `Menu/panel`. The original inventory inferred a container/active retention rule. Sidebery `services/menu.fg.options.tabs.ts:777–789` calls `dedupeTabs`, which keeps the first exact URL (`services/tabs.fg.ts:1350–1365`), as the browser did at the baseline. |
| 375 | Optional panel-menu paste | M | Matched | Source: `tab_menu/panel.rs` offers Paste at the target panel via the shared paste command. Seat: `Menu/custom_layout` proves the shared operation from the tab menu. |
| 528 | Shortcut sort tabs, title ascending | P | Matched | Source: `commands.rs::sort_command` uses the shared title comparator. Unit: numeric collation. |
| 529 | Shortcut sort tabs, title descending | P | Matched | Source: `commands.rs::sort_command` reverses the title comparator for this action. Unit: numeric collation. |
| 530 | Shortcut sort tabs, URL ascending | P | Matched | Source: `commands.rs::sort_command` uses the shared URL comparator. Unit: reversed-host URL ordering. |
| 531 | Shortcut sort tabs, URL descending | P | Matched | Source: `commands.rs::sort_command` reverses the URL comparator for this action. Unit: reversed-host URL ordering. |
| 534 | Shortcut sort panel, title ascending | P | Matched | Source: `commands.rs::sort_command` supplies panel rows to the shared title comparator. Unit: numeric collation. |
| 535 | Shortcut sort panel, title descending | P | Matched | Source: `commands.rs::sort_command` supplies panel rows with reversed title order. Unit: numeric collation. |
| 536 | Shortcut sort panel, URL ascending | P | Matched | Source: `commands.rs::sort_command` supplies panel rows to the shared URL comparator. Unit: reversed-host URL ordering. |
| 537 | Shortcut sort panel, URL descending | P | Matched | Source: `commands.rs::sort_command` supplies panel rows with reversed URL order. Unit: reversed-host URL ordering. |
| 559 | Collapse/Expand nav buttons | P | Matched | Source: `panel_nav.rs::fold_nav_panel` routes to tab branches or active bookmark folders. Seat: `Menu/panel` checks tab collapse via the menu; no dedicated nav-button/bookmark-folder proof. |
| 580 | Group confirmation | M | Matched | Seat: `Menu/tree` types a name, cancels one prompt and confirms the next. Source: Don't ask again is saved on Create. |
| 593 | Right-click close control closes branch | M | Matched | Seat: `Menu/branch_close` closes Atlas and Birch, leaves Cedar and does not open a menu. |

## Native transfer limits and exclusions

- **VERIFIED:** In the pinned GPUI 0.1.19 sources, `src/interactive.rs` defines outbound `ExternalDragPayload::Files` and inbound `FileDropEvent` with `ExternalPaths`; `gpui-fast-linux/src/linux/wayland/client.rs::start_external_drag` accepts those file paths. **INFERRED:** Rows 70–73 and 79 need a GPUI text/URL or app-defined drag payload, or a new Wayland integration; internal history/closed-row transfers do not provide that transport.
- **VERIFIED:** The native window move path operates on the browser's shared profile; `src/engine/sessions.rs` can create an ephemeral `NetworkSession`, but it does not supply a distinct private browser window or suppress its history. Rows 312–313 are missing, not blocked by WPE.
- WebExtensions, cloud sync, profile-to-profile transfer and system- or backend-dependent work are excluded by scope. The in-window Data mode does not claim export; no fake file or system-menu fallback was added.

The complete branch commit list is `git log --reverse --oneline 595f5ab..w3-tabs`.
