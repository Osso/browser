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

Page-created tabs first enter a pending state. The engine returns related views from WebKit's `create` signal and intercepts middle/Ctrl link clicks in navigation policy, then sends `Event::Opened`. Until the UI creates a composition surface and sends `Command::Attach`, the presenter acknowledges and releases any pending-view buffers without importing or displaying them. `Event::CloseRequested` reports `window.close()`; the UI then decides when to send `Command::Close`.

## Tab state events

Each view reports loading, audio/mute, and favicon updates. Favicons are selected near 32 px, converted from WebKit's premultiplied native-endian BGRA bytes to straight RGBA PNG, and sent as shared bytes. The network session's favicon database is enabled for every ephemeral container session. `Command::SetMuted` changes WebKit's muted state. `Command::Reopen` replaces a tab's view with one on the requested container session, while preserving its tab id and Wayland surface and loading its current URI. Back, forward, reload, and stop commands call the matching WebKit operation; navigation events report whether history can move in either direction. Every ephemeral container session enables Intelligent Tracking Prevention and logs its read-back state at startup.

## Input

Over a native surface gpui-fast skips bubble-phase mouse listeners and its hit test stops at the surface. So:

- pointer input comes from `WindowComposition::on_input` (window-content logical pixels) through a channel into `Page::pointer`; a press captures the pointer until release, so drags keep reporting outside the page;
- the page sets the window cursor (`set_window_cursor_style`) while the pointer is over its surface, from WebKit's `mouse-target-changed`;
- keys and focus stay on the page element's `FocusHandle`.

## Scale

`Command::Resize` sends the logical page size and the window scale; WebKit renders at device pixels. At fractional scales WebKit floors the device size while niri rounds the destination (945 logical px at 13/12: 1023 px buffer, 1024 px on screen).

## GPU features and video

WebKit's defaults already enable hardware acceleration, accelerated compositing, accelerated 2D canvas and WebGL/WebGL2; `src/engine.rs` sets no `Settings`. `cargo run --example features -- <words>` lists WebKit's runtime features with their state.

WebGPU stays off. Arch's `wpewebkit` 2.54.3 compiles the WebGPU IPC layer but links no WebGPU backend (no Dawn, no Vulkan library), and the feature is marked `Unstable`. With the flag on, `navigator.gpu` appears but `requestAdapter()` never settles, which is worse for sites than an absent API.

Video plays through GStreamer. Hardware decode needs `gst-plugin-va`: its `vah264dec`, `vavp9dec` and `vaav1dec` have rank primary+1 and win over software decoders. Without it, VP9 and AV1 fall back to software and High-profile H.264 does not play at all (`openh264dec` decodes only constrained baseline). GStreamer's Vulkan decoders have rank none and are never picked. VP9 720p30 costs the web process 4.4% of one core with VA, 12.6% in software.

## Checks

- `scripts/smoke.py`: shell, input, containers' cookie isolation and DMA-BUF import in a private cage seat running a nested niri (cage has no implicit pointer grab, so drags that leave the page need niri).
- `scripts/scale_check.py`: device-pixel buffers at niri scale 13/12 and a clean exit after the compositor closes the window.
- `scripts/cursor_check.py`: screenshots with the cursor over a link, a field and the sidebar (checked by eye).
- `scripts/gpu_check.py`: WebGL/WebGL2 present, `navigator.gpu` absent, H.264/VP9/AV1 clips play through VA decoders (fixtures served with byte ranges, which MP4 playback needs).
- `scripts/perf.py`: CPU per process and presented frames/s for a 60 fps animation.
