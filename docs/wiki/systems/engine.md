# Engine and page presentation

How WebKit pages get from WPE WebKit onto the GPUI window. Contract:
[docs/specs/browser.md](../../specs/browser.md).

## Threads

| Thread | Owns | Talks to |
|---|---|---|
| GPUI (main) | window, shell UI, one native composition surface per tab | engine via `Command`s; receives `Event`s |
| `webkit` | default GLib context, `WebView`s, our `WPEDisplay`, the `Presenter` | Wayland requests on GPUI's `wl_display` |
| `wayland-present` | the presenter's Wayland event queue | forwards `PresentEvent`s to `webkit` |

Channels are `futures` unbounded channels; neither side polls.

## Frame path (zero-copy)

1. `Page::add_tab` creates a gpui-fast native surface (`WindowComposition::create_native_surface`): a desynchronized `wl_subsurface` with a `wp_viewport` sized to the page area's logical bounds. Its `wl_surface` pointer goes to the engine in `Command::Open`.
2. `wpe_display.rs` registers `BrowserWPEDisplay` (subclass of `WPEDisplay`) and `BrowserWPEView` (subclass of `WPEView`) with raw GObject calls. The headless types are final, so the display wraps an inner `WPEDisplayHeadless` for `get_egl_display` / `get_drm_device`, and creates `WPEToplevelHeadless` toplevels.
3. WebKit calls the view's `render_buffer` with a `WPEBufferDMABuf`. `presenter.rs` imports each buffer once (`zwp_linux_buffer_params_v1.create`, waiting for `created`; never `create_immed`, whose failure is a protocol error that would kill GPUI's connection too), then attaches, damages, requests a frame callback and commits.
4. The frame callback becomes `wpe_view_buffer_rendered`; `wl_buffer.release` becomes `wpe_view_buffer_released`. `buffers_changed` destroys `wl_buffer`s of buffers WebKit dropped.
5. GPUI positions and shows the surface: `set_bounds` (device pixels) follows the page element's layout, `set_visible` shows only the active tab.

The `wl_surface` belongs to GPUI's connection. The presenter wraps it with `ObjectId::from_ptr` on a `Backend::from_foreign_display` connection (libwayland, `client_system`), so requests share GPUI's socket while events for objects it creates land on its own queue.

Lifetime: `Command::Close` makes the engine forget the surface, then it answers `Event::Closed`; only then does the page remove the surface from the composition. `Engine::drop` joins the WebKit thread after it closes every tab.

## Input

Over a native surface gpui-fast skips bubble-phase mouse listeners and its hit test stops at the surface. So:

- pointer input comes from `WindowComposition::on_input` (window-content logical pixels) through a channel into `Page::pointer`; a press captures the pointer until release, so drags keep reporting outside the page;
- the page sets the window cursor (`set_window_cursor_style`) while the pointer is over its surface, from WebKit's `mouse-target-changed`;
- keys and focus stay on the page element's `FocusHandle`.

## Scale

`Command::Resize` sends the logical page size and the window scale; WebKit renders at device pixels. At fractional scales WebKit floors the device size while niri rounds the destination (945 logical px at 13/12: 1023 px buffer, 1024 px on screen).

## Checks

- `scripts/smoke.py`: shell, input, containers' cookie isolation and DMA-BUF import in a private cage seat running a nested niri (cage has no implicit pointer grab, so drags that leave the page need niri).
- `scripts/scale_check.py`: device-pixel buffers at niri scale 13/12 and a clean exit after the compositor closes the window.
- `scripts/cursor_check.py`: screenshots with the cursor over a link, a field and the sidebar (checked by eye).
- `scripts/perf.py`: CPU per process and presented frames/s for a 60 fps animation.
