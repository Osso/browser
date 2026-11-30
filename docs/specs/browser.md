# Browser

A desktop web browser with container-separated tabs. The window is GPUI
(`gpui-kit` with the `gpui-fast` backend); pages are rendered by WPE WebKit,
without GTK, on a dedicated thread, and shown on native Wayland subsurfaces
without copying frames. Source: `src/`.

## What it must do

### Engine

- [x] Pages render through WPE WebKit; the binary does not link GTK, GDK or libadwaita (smoke: "binary links no GTK")
- [x] Frames reach the window as DMA-BUFs attached to the tab's Wayland surface, never read back to the CPU (smoke: "frames reach the surface as imported DMA-BUFs")
- [x] At a fractional scale, WebKit renders at device pixels (`scale_check.py`: buffers wider than the logical page)
- [x] Closing the window exits the process with status 0 (`scale_check.py`)
- [ ] WebKit runs on its own thread; a frame import blocks only that thread
- [ ] Only the active tab's view is mapped and its surface visible; other tabs do not render
- [ ] An engine or surface failure is shown in the window, not silently ignored
- [x] WebGL and WebGL2 are available (`gpu_check.py`)
- [x] `navigator.gpu` is absent while the WebKit build has no WebGPU backend, so feature detection does not find an adapter request that never settles (`gpu_check.py`)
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

### Tabs and containers

- [x] Four containers (Default, Work, Personal, Shopping); selecting one shows only its tabs, "All" shows every tab (smoke)
- [x] Each container has its own ephemeral network session: a cookie set in a Default tab is not sent to a Work tab, and stays in Default (smoke cookie steps; `examples/cookie_sessions.rs`)
- [x] New tabs (button or Ctrl+T) open in the selected container (smoke: "new tab opens in the selected container")
- [x] Clicking a tab row selects it; middle-click closes it (smoke)
- [ ] Moving a tab to another container reopens its view on that session while keeping the TabId, surface, and current URI
- [ ] Page-created tabs from `target=_blank` and `window.open()` get shared unique ids, use their opener's network session, and attach only after the UI creates their surface (`scripts/links_check.py`)
- [ ] Middle-clicking or Ctrl-clicking a link opens one background tab and leaves the opener URL unchanged (`scripts/links_check.py`)
- [ ] `window.close()` sends a close request to the UI (`scripts/links_check.py`)
- [x] The last tab cannot be closed (smoke: "the last tab cannot be closed")
- [x] Tab rows show the page title (smoke: "tab title follows the page"), cut to 25 characters with "..." (`settings.rs` tests)
- [x] The URL bar follows the active tab's URL (smoke: link click, tab switch)

### Tab state

- [ ] Every container session enables WebKit Intelligent Tracking Prevention
- [ ] The engine reports loading, audio/muted state, and a 32 px-nearest favicon as PNG bytes; the UI can mute a tab (`scripts/links_check.py`)

### Navigation and search

- [ ] Back, forward, reload, and stop commands control WebKit; the engine reports back/forward availability when history can change
- [x] Enter in the URL bar loads the text; text without a scheme gets `https://` (smoke; `settings.rs` tests)
- [x] Ctrl+F opens the search bar; Escape closes an open panel, also after clicking inside it, and gives the keyboard back to the page (smoke)
- [x] A search query starting with a known shortcut and a space (`b g y a d w`) uses that engine with the rest of the query; otherwise the default engine gets the whole query (`settings.rs` tests; smoke: Wikipedia search)
- [x] The search bar shows which engine the current query will use (smoke: "search bar names the engine for the w prefix")
- [x] The settings panel sets the default engine used by unprefixed queries (smoke: "the settings panel changes the default engine")

## How it works

- [docs/wiki/systems/engine.md](../wiki/systems/engine.md)

## Implementation inventory

- `src/main.rs` — opens the window, starts the engine on GPUI's Wayland display
- `src/engine.rs` — WebKit thread: web views, network sessions, input dispatch, tab lifecycle
- `src/wpe_display.rs` — `WPEDisplay` / `WPEView` subclasses that route `render_buffer` to the presenter
- `src/presenter.rs` — DMA-BUF import, attach/commit, frame callbacks and buffer release
- `src/page.rs` — page element: one native surface per tab, bounds, visibility, pointer/key/focus input, cursor
- `src/input.rs` — GPUI input → WPE keysyms, buttons, modifiers, scroll deltas
- `src/browser.rs` — window shell: containers, tabs, URL bar, search, settings
- `src/settings.rs` — search engines, URL normalization, title truncation
- `src/stats.rs` — presented frame rate and per-commit cost logging
- `examples/wpe_headless.rs` — headless load-and-dump proof
- `examples/features.rs` — lists WebKit runtime features and their state

## Tests asserting this spec

- `src/settings.rs` (`tests`)
- `src/input.rs` (`tests`)
- `scripts/smoke.py` — private seat (cage + nested niri), 37 steps
- `scripts/links_check.py` — private seat, page-created tabs and link-click routing
- `examples/cookie_sessions.rs` — two ephemeral sessions do not share cookies (headless WebKit)
- `scripts/scale_check.py` — nested niri at scale 13/12
- `scripts/cursor_check.py` — cursor screenshots (by eye)
- `scripts/gpu_check.py` — WebGL, WebGPU absence, VA video decode
- `scripts/perf.py` — CPU and frame rate

## Known gaps (current cycle)

- [ ] At fractional scales WebKit floors the buffer size and niri rounds the destination, so the page is stretched by up to one device pixel (1023 → 1024 px at 13/12)

## Out of scope

- WebGPU: needs a WebKit build with a WebGPU backend; revisit when Arch's `wpewebkit` links one

- Back/forward/reload buttons, downloads: the GTK version had none
- Persistent sessions or settings: the GTK version kept none
- X11 sessions: pages are presented on Wayland subsurfaces
