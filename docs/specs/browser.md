# Browser

A desktop web browser with isolated tab panels, tree tabs, browsing history and
an address bar. The GPUI window (`gpui-kit` with the `gpui-fast` backend) hosts
WPE WebKit pages on native Wayland surfaces without copying frames. Source:
`src/`. See the [engine wiki](../wiki/systems/engine.md) for the architecture.

## What it must do

### Engine

- [x] Pages render through WPE WebKit; the binary does not link GTK, GDK or libadwaita (smoke: "binary links no GTK")
- [x] Frames reach the window as DMA-BUFs attached to the tab's Wayland surface, never read back to the CPU (smoke: "frames reach the surface as imported DMA-BUFs")
- [x] At a fractional scale, WebKit renders at device pixels (`scale_check.py`: buffers wider than the logical page)
- [x] Closing the window exits the process with status 0 (`scale_check.py`)
- [ ] WebKit runs on its own thread; a frame import blocks only that thread
- [ ] Only the active web tab's view is mapped and its surface visible; internal pages hide web content
- [ ] An engine or surface failure is shown in the window, not silently ignored
- [x] WebGL and WebGL2 are available (`gpu_check.py`)
- [x] `navigator.gpu` is absent while the WebKit build has no WebGPU backend (`gpu_check.py`)
- [x] H.264, VP9 and AV1 video decode on the GPU through VA-API when `gst-plugin-va` is installed (`gpu_check.py`: `vah264dec`, `vavp9dec`, `vaav1dec`)
- [ ] A 60 fps page costs the browser process no more CPU than the GTK build did (`perf.py`: 1.8% vs 3.9% of one core, measured by hand)

### Input

- [x] Clicks reach the page in page-local logical pixels (smoke: "click reaches the page at page coordinates")
- [x] A drag that starts on the page reports its release outside the page (smoke in nested niri: "a drag that leaves the page still reports its release"; `input.rs` pointer test)
- [x] The right button reaches the page as DOM button 2 (smoke); buttons map to WPE numbers left 1, middle 2, right 3, back 8, forward 9 (`input.rs` tests)
- [x] A wheel notch is one WebKit scroll step (76 px in WebKit 2.54); touchpad scrolling is sent as precise pixels (smoke wheel steps, `input.rs` tests)
- [x] Keys reach the page as XKB keysyms with the hardware keycode, so DOM `key` and `code` are set (smoke: "keydown reports the key", "keydown reports the physical code"; `input.rs` tests)
- [x] Control, Shift, Alt and Super map to WPE modifier bits; a held button adds its button bit to moves (`input.rs` tests; smoke: Ctrl+A)
- [x] The page has keyboard focus after loading a URL (smoke: "page has focus after loading")
- [ ] The page gets keyboard focus after a click on it
- [ ] The cursor is a pointing hand over links and an I-beam over editable content (`cursor_check.py` screenshots, checked by eye)

### Sidebar and panels

- [ ] Four panels, in order: Tabs, Reddit, Youtube, Globalcomix. Each has its own ephemeral network session; cookies stay within that panel (`examples/cookie_sessions.rs` proves session isolation, not the new shell)
- [ ] The compact dark Proton-style sidebar has an icon navigation bar with tab counts, wheel switching and empty-panel hiding by default; hidden panels remain selectable, and switching restores the panel's last active tab
- [ ] Tab rows show the favicon, title, tree indent and guides, loading indicator, audio/mute control, active highlight and hover close button. Click selects a row; middle-click closes it
- [ ] Pinned tabs appear in a shared favicon grid above the tree; drag between the grid and tree to pin/unpin
- [ ] Click a parent's favicon to fold or unfold the branch; show the folded descendant count
- [ ] The last tab cannot be closed, including by branch close
- [ ] Moving a branch across panels reloads its pages on the destination session but preserves tab IDs and surfaces

### Tab tree and drag and drop

The checked requirements below cover the tree model, not GPUI event wiring.

- [x] Placement supports new top-level tabs at the panel start, page-opened siblings after the opener's whole branch, and insertion as the last child (`tabs.rs`: `insert_placement_rules_keep_branch_order`)
- [ ] By default the new-tab button and Ctrl+T use panel-start placement; middle-click on the new-tab button creates a child of the active tab; page-opened tabs use sibling placement
- [x] Closing a folded parent with branch-close enabled removes its whole branch; closing an unfolded parent outdents its children (`tabs.rs`: `remove_folded_branch_and_outdent_unfolded_children`)
- [x] After close, selection prefers the next visible tab in the same panel, skipping folded descendants (`tabs.rs`: `next_active_stays_in_panel_and_skips_folded_descendants`)
- [x] Folding hides descendants; rows report depth and descendant count (`tabs.rs`: `rows_hide_folded_descendants_and_report_branch_lengths`)
- [x] Pinning outdents children and removes the pinned tab from the tree; unpinning places it at the panel start (`tabs.rs`: `pinning_outdents_children_and_unpinning_starts_panel`)
- [x] Branch moves support before, inside and after positions, and moving to another panel while preserving descendants (`tabs.rs`: `move_branch_before_inside_after_and_across_panels`)
- [x] Drop targets resolve tree depth, sibling/child positions and panel end, including the gap before a first child (`tabs.rs`: `drop_target_resolves_first_child_sibling_outdent_end_and_inside`, `drop_before_a_row_uses_the_gap_above_it`)
- [ ] Dragging uses the middle half of a row for inside drops and horizontal pointer offset in 12 px steps for depth; a marker shows the destination. Dropping on a panel button moves the branch to its end. Hovering inside a row for 750 ms activates it

### Page-opened tabs and tab state

- [x] `target=_blank` and `window.open()` emit one foreground open event each; middle-click and Ctrl-click on plain links emit one background open event each without navigating the opener (`links_check.py`)
- [x] Plain link clicks navigate the opener without opening a tab; `window.close()` emits a close request (`links_check.py`)
- [ ] Page-opened tabs inherit the opener's session, get IDs from the same allocation sequence as UI-created tabs and display only after the UI attaches their surfaces
- [ ] The UI activates foreground opens, leaves background opens inactive and handles page-requested closes
- [x] The WebKit page icon reaches the engine as a present favicon event for the 32 px fixture (`links_check.py`)
- [ ] The engine supplies loading and audio/muted state, selects the favicon nearest 32 px and sends valid PNG bytes; the UI can mute a tab

### Address bar and search

- [ ] The Vivaldi-style toolbar has back/forward controls with availability, reload/stop, a rounded dark address field, security icon, highlighted host and no Go button; the field follows the active tab URL
- [ ] Back, forward, reload and stop control the active WebKit page; Enter in the address field loads the selected or typed target
- [x] A shortcut followed by a space searches its engine: `b` Brave, `g` Google, `y` YouTube, `a` Amazon, `d` DuckDuckGo, `w` Wikipedia. A standalone shortcut is ordinary text; unprefixed search uses Brave by default and respects the selected default engine (`settings.rs` tests: `shortcut_prefix_selects_engine_and_strips_prefix`, `unknown_prefix_uses_default_engine_with_whole_query`, `single_word_is_never_a_shortcut`, `address_bar_searches_with_shortcuts_and_loads_urls`)
- [x] URL-like text (explicit scheme, bare dotted host or IPv4 address, localhost, optional port/path) loads as a URL with HTTPS if no scheme is specified; other text searches (`settings.rs`: `urls_get_https_unless_they_have_a_scheme`, `address_bar_searches_with_shortcuts_and_loads_urls`)
- [ ] The address field offers history suggestions with Up/Down selection, Enter to open and Escape to dismiss; the configured history suggestion limit applies
- [ ] Ctrl+F opens the search bar, which names the engine for the current query; Escape dismisses the overlay and gives focus back to the page

### History

- [x] The JSONL store persists visits and title changes, skips malformed lines, merges only consecutive visits to the same URL within 30 seconds, and restores history after restart (`history.rs`: `record_load_round_trip`, `malformed_line_is_skipped_and_logged`, `merges_only_consecutive_visits_within_thirty_seconds`, `title_update_survives_reload`)
- [x] The store supports day groups with supplied time-zone offsets, case-insensitive title/URL filtering, suggestions ranked by frequency then recency, and clearing both memory and disk (`history.rs`: `groups_days_with_fixed_offset_and_labels`, `filter_matches_title_and_url_case_insensitively`, `suggestions_rank_by_count_then_recency`, `clear_truncates_file_and_memory`)
- [ ] Page visits are recorded when history is enabled in `$XDG_DATA_HOME/browser/history.jsonl` (default `~/.local/share/browser/history.jsonl`)
- [ ] The sidebar history panel shows newest-first, collapsible day groups with titles, URLs and visit times; grouping and times use the local offset for each visit, including daylight-saving changes. Search filters visits. Left-click opens in the current tab; middle-click opens a new tab. Clearing history requires confirmation

### Preferences and tracking prevention

- [x] Preferences have registered typed defaults, validate choice and integer ranges, persist only changed values in TOML across restart and remove changes on reset. Unknown or incorrectly typed stored keys are ignored (`prefs.rs`: `defaults_are_available_without_a_file`, `set_persists_only_modified_values_and_reload_restores_them`, `reset_removes_preference_from_file`, `rejects_invalid_choice_and_integer_range`, `ignores_unknown_keys_and_wrongly_typed_values`)
- [x] The registry supports case-insensitive preference-name filtering, modified-value reporting and Boolean toggles (`prefs.rs`: `rows_filter_case_insensitively_and_report_modified_values`, `toggle_changes_boolean_preference`)
- [ ] `about:config` is a browser-rendered preference page, accessible from the address field and settings button. It supports name search, modified-only filtering, typed edits, toggles and reset, and saves to `$XDG_CONFIG_HOME/browser/prefs.toml` (default `~/.config/browser/prefs.toml`)
- [ ] Preferences control history recording and suggestion limit, default search engine, empty-panel hiding and wheel switching, new-tab and page-opened-tab placement, and folded-branch closing
- [ ] WebKit Intelligent Tracking Prevention is enabled by default for every panel session; changing `privacy.tracking_prevention` applies to all sessions

## How it works

- [Engine and page presentation](../wiki/systems/engine.md)

## Implementation inventory

- `src/main.rs` — opens the window, starts the engine on GPUI's Wayland display
- `src/engine.rs` — WebKit thread: web views, network sessions, input dispatch, tab lifecycle
- `src/wpe_display.rs` — `WPEDisplay` / `WPEView` subclasses that route `render_buffer` to the presenter
- `src/presenter.rs` — DMA-BUF import, attach/commit, frame callbacks and buffer release
- `src/page.rs` — native surface per tab, bounds, visibility, input, focus and cursor
- `src/input.rs` — GPUI input to WPE keysyms, buttons, modifiers and scroll deltas
- `src/browser.rs` — window shell, tab lifecycle, navigation and UI coordination
- `src/browser/sidebar.rs`, `src/browser/style.rs` — panel and tab rendering, drag and drop, style constants
- `src/tabs.rs` — tab tree and drop-target rules
- `src/browser/toolbar.rs` — address field, navigation controls and suggestion dropdown
- `src/settings.rs` — search engines and address resolution
- `src/history.rs`, `src/browser/history_panel.rs` — history store and sidebar history view
- `src/prefs.rs`, `src/browser/config_page.rs` — preference store and internal editor
- `src/stats.rs` — presented frame rate and per-commit cost logging
- `examples/wpe_headless.rs` — headless load-and-dump proof
- `examples/features.rs` — lists WebKit runtime features and their state

## Tests asserting this spec

- `src/input.rs`, `src/tabs.rs`, `src/settings.rs`, `src/history.rs`, `src/prefs.rs` — unit tests cited above
- `src/browser/toolbar.rs`, `src/browser/history_panel.rs`, `src/browser/config_page.rs` — component unit tests; do not prove integrated UI behavior
- `scripts/smoke.py` — private seat (cage + nested niri); previous shell (37 steps)
- `scripts/links_check.py` — private seat; engine link routing, open/close events and favicon event
- `examples/cookie_sessions.rs` — two ephemeral sessions do not share cookies (headless WebKit)
- `scripts/scale_check.py` — nested niri at scale 13/12
- `scripts/cursor_check.py` — cursor screenshots (by eye)
- `scripts/gpu_check.py` — WebGL, WebGPU absence and VA video decode (9 checks)
- `scripts/perf.py` — CPU and frame rate

## Known gaps (current cycle)

- [ ] Integrated verification of the new sidebar, toolbar, history panel, preference editor and tracking prevention
- [ ] At fractional scales WebKit floors the buffer size and niri rounds the destination; see [scale](../wiki/systems/engine.md#scale)

## Out of scope

- WebGPU: needs a WebKit build with a WebGPU backend
- Persistent network sessions and downloads: not in the current scope
- Sidebar multi-select, context menus, panel search, snapshots and bookmarks: excluded from the sidebar scope
- X11 sessions: pages are presented on Wayland subsurfaces
