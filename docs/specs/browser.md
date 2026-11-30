# Browser

A desktop web browser with container-separated tabs. The window is GPUI
(`gpui-kit`); pages are rendered by WPE WebKit, without GTK, on a dedicated
thread. Source: `src/`.

## What it must do

### Engine

- [ ] Pages render through WPE WebKit; the binary does not link GTK
- [ ] WebKit runs on its own thread; the GPUI thread never blocks on it
- [ ] Only the active tab's view is mapped; other tabs do not render
- [ ] Each frame reaches GPUI as packed BGRA rows, whatever the source stride (`pack_rows`)
- [ ] When several frames of a tab arrive before GPUI handles them, only the newest is converted (`latest_frames_only`)
- [ ] An engine start failure is shown in the window, not silently ignored

### Input

- [ ] Pointer moves, button presses/releases, scrolling and leaving reach the page in page-local logical pixels
- [ ] A drag that starts on the page keeps reporting moves and the release outside it
- [ ] Buttons map to WPE numbers: left 1, middle 2, right 3, back 8, forward 9
- [ ] Wheel notches scroll 40 px each; touchpad scrolling is sent as precise pixels
- [ ] Keys reach the page as XKB keysyms: the typed character for printable keys, named keysyms for editing and navigation keys, F1–F35
- [ ] Control, Shift, Alt and Super map to WPE modifier bits; a held button adds its button bit to moves
- [ ] The page has keyboard focus after a click on it or after loading a URL
- [ ] The cursor is a pointing hand over links and an I-beam over editable content

### Tabs and containers

- [ ] Four containers (Default, Work, Personal, Shopping), each with its own ephemeral network session
- [ ] New tabs (button or Ctrl+T) open in the selected container, or Default when "All" is selected
- [ ] Clicking a tab row selects it; middle-click closes it; the last tab cannot be closed
- [ ] Selecting a container shows only its tabs; "All" shows every tab
- [ ] Tab rows show the container color and the page title, cut to 25 characters with "..."
- [ ] The URL bar follows the active tab's URL

### Navigation and search

- [ ] Enter or "Go" in the URL bar loads the text; text without a scheme gets `https://`
- [ ] Ctrl+F or the search button toggles the search bar; Escape closes an open panel and otherwise goes to the page
- [ ] A search query starting with a known shortcut and a space (`b g y a d w`) uses that engine with the rest of the query; otherwise the default engine gets the whole query
- [ ] The search bar shows which engine the current query will use
- [ ] The settings panel sets the default engine

## How it works

- [docs/wiki/systems/engine.md](../wiki/systems/engine.md) (stub)

## Implementation inventory

- `src/main.rs` — starts the engine and opens the window
- `src/engine.rs` — WebKit thread: headless WPE display, web views, frame readback, input dispatch
- `src/page.rs` — page element: paints frames, forwards input and focus
- `src/input.rs` — GPUI input → WPE keysyms, buttons, modifiers, scroll deltas
- `src/browser.rs` — window shell: containers, tabs, URL bar, search, settings
- `src/settings.rs` — search engines, URL normalization, title truncation
- `src/stats.rs` — frame rate and per-frame cost logging
- `examples/wpe_headless.rs` — headless load-and-dump proof

## Tests asserting this spec

- `src/settings.rs` (`tests`)
- `src/input.rs` (`tests`)
- `src/engine.rs` (`tests`)
- `src/browser.rs` (`tests`)

## Known gaps (current cycle)

- [ ] Key events carry keycode 0, so DOM `KeyboardEvent.code` is empty
- [ ] Frames are copied GPU → CPU → GPU each frame (see PLAN.md Phase 3)

## Out of scope

- Back/forward/reload buttons, `target=_blank` windows, downloads: the GTK version had none
- Persistent sessions or settings: the GTK version kept none
