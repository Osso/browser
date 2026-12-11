# W2b Sidebery panel coverage

This table reconciles the 52 rows in the Panels, Panel configuration, Panel templates, Nav layout, Nav bar, and New-tab bar areas of the Sidebery inventory. See the [browser contract](../../specs/browser.md#sidebar-and-panels). `MATCHED` means the native behavior and relevant defaults match; `PARTIAL` records a difference. Runtime evidence comes from `scripts/panels_check.py`, the targeted `sidebar_check.py` cases, and Rust tests. The table distinguishes that evidence from source inspection.

| Area | Inventory row | Status | Evidence or gap |
|---|---|---|---|
| Nav bar | `navBarLayout` | PARTIAL | VERIFIED: the horizontal bar supports a wrapped layout but not vertical or hidden modes. |
| Nav bar | `navBarInline` | PARTIAL | VERIFIED: the default is inline with overflow; the non-inline mode wraps rather than using Sidebery's separate navigation layouts. |
| Nav bar | `navBarSide` | MISSING | VERIFIED: there is no left/right choice for a vertical bar. |
| Nav bar | `navBtnCount` | MATCHED | VERIFIED: `sidebar.nav_counts` defaults on; the badge omits zero, and `sidebar_check.py` checks visible tab counts. |
| Nav bar | `hideEmptyPanels` | MATCHED | VERIFIED: empty panels, including the active empty panel, are hidden by default and remain selectable from the picker. |
| Nav bar | `hideDiscardedTabPanels` | MISSING | VERIFIED: the nav plan does not filter a panel whose tabs are all unloaded. |
| Nav bar | `navActTabsPanelLeftClickAction` | MATCHED | VERIFIED: the mouse registry defaults to `none` and the nav handler dispatches scroll and new-tab choices. |
| Nav bar | `navActTabsPanelLeftClickTabPos` | MATCHED | VERIFIED: the mouse registry defaults to `general`; the panel click handler passes the configured placement. |
| Nav bar | `navActBookmarksPanelLeftClickAction` | MISSING | VERIFIED: the Bookmarks launcher toggles its view; it has no configurable re-click action. |
| Nav bar | `navTabsPanelMidClickAction` | MATCHED | VERIFIED: the tab-panel handler uses the mouse registry and defaults to discard. |
| Nav bar | `navBookmarksPanelMidClickAction` | MISSING | VERIFIED: the Bookmarks launcher has no middle-click action. |
| Nav bar | `navSwitchPanelsWheel` | MATCHED | VERIFIED: the mouse preference defaults off; `sidebar_check.py` verifies switching when enabled. |
| Nav bar | `subPanelRecentlyClosedBar` | PARTIAL | VERIFIED: an enabled-by-default picker launcher shows and restores closed tabs, not a Sidebery bottom-bar subpanel. |
| Nav bar | `subPanelBookmarks` | PARTIAL | VERIFIED: an enabled-by-default launcher opens the native Bookmarks view, not a panel-local subpanel. |
| Nav bar | `subPanelHistory` | PARTIAL | VERIFIED: an enabled-by-default launcher opens the native History view, not a panel-local subpanel. |
| Nav bar | `subPanelSync` | EXCLUDED | VERIFIED: browser sync was excluded from this scope. |
| Panels | `skipEmptyPanels` | MATCHED | VERIFIED: `sidebar.skip_empty_panels` defaults off and panel cycling consults it independently of the nav visibility setting. |
| Nav layout | Initial nav order | PARTIAL | VERIFIED: the saved token order is `panels add_tp sp-0 settings`; preserve four browser panels and the enabled auxiliary launchers. |
| Nav layout | `settings` nav button | MATCHED | VERIFIED: the Settings button opens `about:config`. |
| Nav layout | `add_tp` nav button | MATCHED | VERIFIED: the seat opens the creation editor from the Add Panel button. |
| Nav layout | `sp-0` nav spacer and `sd-*` delimiters | MATCHED | VERIFIED: saved spacer and delimiter tokens render outside inline mode. Non-inline rendering has no dedicated seat check. |
| Nav layout | `search` nav button | MATCHED | VERIFIED: the optional button toggles native sidebar search in dynamic mode in the seat. |
| Nav layout | `create_snapshot` nav button | EXCLUDED | VERIFIED: saved snapshots were removed from the browser on 2026-12-11. |
| Nav layout | `remute_audio_tabs` nav button | PARTIAL | VERIFIED: the seat proves mute and unmute. Right-click selects an audible tab; the Sidebery middle-click pause/resume action is absent. |
| Nav layout | `collapse` / `expand` nav buttons | PARTIAL | VERIFIED: the seat folds inactive tab branches and expands all tab branches. This does not implement bulk Bookmark folder actions. |
| Nav layout | Hidden-panels picker | PARTIAL | VERIFIED: it lists empty, manually hidden, and inline-overflowed items. Session save preserves manual hide; the sidebar width is fixed. |
| Nav layout | Reorder nav items and panels by drag | PARTIAL | VERIFIED: dragging panels changes saved order and retains IDs. Static nav controls move via the layout preference, not by drag. |
| Nav layout | Panel icon, label, selected state and counts | MATCHED | VERIFIED: saved icons/colors render with labels, selected state and optional counts. |
| Nav layout | Panel update and filtered count indicators | PARTIAL | VERIFIED: it shows urgent dots and filtered counts. There is no separate panel update badge. |
| Nav layout | Panel audio indicator and controls | MISSING | VERIFIED: the nav panel button has no per-panel audio indicator or toggle. The panel menu has a mute action. |
| Nav layout | Settings devtools and debug gestures | EXCLUDED | VERIFIED: Firefox extension debugging is outside the native browser scope. |
| Panel templates | Tab panel: name, icon, color and identity | MATCHED | VERIFIED: new panels have stable generated IDs, the Tabs icon and toolbar color; users can edit the label and preset icon/color. |
| Panel templates | Tab panel: `lockedPanel`, `skipOnSwitching`, `noEmpty` | MATCHED | VERIFIED: all default off and survive editing. The seat also checks that the last closed tab is replaced in a keep-nonempty panel. |
| Panel templates | Tab panel: `newTabCtx`, `dropTabCtx` | PARTIAL | VERIFIED: panel default new-tab containers are editable and used in the seat; a drop-target container override is absent. |
| Panel templates | Tab panel: `moveRules`, `moveExcludedTo` | MISSING | VERIFIED: panel definitions have no automatic routing or exclusion destinations. Container site rules are separate. |
| Panel templates | Tab panel: `bookmarksFolderId` | MISSING | VERIFIED: editable tab panels do not store a linked Bookmark folder. |
| Panel templates | Tab panel: `newTabBtns` | PARTIAL | VERIFIED: new panels start with only the plus. The editable list supports URL and container shortcuts, not the full Sidebery shortcut types. |
| Panel templates | Bookmarks panel: `rootId`, `viewMode`, `autoConvert` | PARTIAL | VERIFIED: the native view displays a bookmark tree but has no per-panel root, recent-view choice or automatic conversion. |
| Panel templates | Bookmarks panel: name/icon/color, lock/temp/skip | MISSING | VERIFIED: the Bookmarks view is fixed, not an editable panel template. |
| Panel templates | History panel: name/icon/color/view, lock/temp/skip | PARTIAL | VERIFIED: the fixed History view has a launcher but is not an editable panel instance. |
| Panel templates | Sync panel: name/icon/color/view, lock/temp/skip | EXCLUDED | VERIFIED: browser sync was excluded from this scope. |
| Panel configuration | Quick create/edit popup: name, icon and color | PARTIAL | VERIFIED: the seat sets these fields on tab panels. Bookmark-panel creation and edit are absent. |
| Panel configuration | Full panel editor / custom icon source | PARTIAL | VERIFIED: the tab panel editor uses the Sidebery preset icon set. Import by text, file or URL and image tint are absent. |
| Panel configuration | Site-rule popup | MISSING | VERIFIED: existing file-based container site rules have no panel editor popup. |
| Panel configuration | Container create/edit popup and color mark | PARTIAL | VERIFIED: containers have color marks and file-based configuration, not a container editor popup. |
| Panel configuration | Group configuration popup | MISSING | VERIFIED: the tab menu can make groups, but creation has no standalone configuration prompt. |
| Panel configuration | Window picker and optional preview | IN-FLIGHT | UNVERIFIED: the windows branch is outside this handoff. |
| Panel configuration | Panel confirmation and processing feedback | PARTIAL | VERIFIED: the removal dialog lets the user choose whether to move or close tabs. There is no bulk progress or cancellation UI. |
| New-tab bar | Primary plus and optional shortcut controls | MATCHED | VERIFIED: the plus follows the tab rows, shortcuts are optional, and the seat opens a configured URL shortcut. |
| New-tab bar | Ctrl-click to create a child | MATCHED | VERIFIED: the seat creates a child with Ctrl-click, then observes it disappear and return with the parent's collapse/expand actions. |
| New-tab bar | Shortcut buttons by URL, container, or configured input | PARTIAL | VERIFIED: URL, container, and container-plus-URL shortcuts are supported; generic input and rule actions are absent. |
| New-tab bar | Drag a new-tab shortcut; support dropping links and managing shortcuts | PARTIAL | VERIFIED: the panel editor manages the shortcut list. Shortcut drag, link drop and a right-click shortcut editor are absent. |
