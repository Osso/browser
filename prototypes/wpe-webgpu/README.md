# Linux WebGPU experiment for WPE 2.54.3

This is an experimental engine port, not a browser setting. The patch uses WebKit's existing WebGPU IPC to request a `wgpu` Vulkan adapter in the GPU process. It does not grant the web process new device access. A local page obtained a device, rendered a red canvas, and rendered it green after a trusted click. The public Halcyon homepage rendered and responded to wheel down/up in a release browser launched with this private engine; this is not a complete WebGPU implementation.

## Build in the repository's `target` directory

From the repository root, unpack the official `wpewebkit-2.54.3.tar.xz` under `target/halcyon-engine/` after checking its SHA-256: `787afd32ae23eac061621465390f44a462e874a9ebaba0b65521d7237fa8a5e4`. Use the prefix below, not `/usr`. No system package replacement is needed.

```sh
P="$PWD/prototypes/wpe-webgpu"
T="$PWD/target/halcyon-engine"
S="$T/wpewebkit-2.54.3"
cargo build --manifest-path "$P/native/Cargo.toml" --locked --target-dir "$T/native"
patch -d "$S" -p1 < "$P/engine.patch"
patch -d "$S" -p1 < "$P/gpu-sandbox.patch"
patch -d "$S" -p1 < "$P/isolated-shared-memory.patch"
patch -d "$S" -p1 < "$P/canvas-factories.patch"
patch -d "$S" -p1 < "$P/canvas-ipc.patch"
patch -d "$S" -p1 < "$P/canvas-context.patch"
patch -d "$S" -p1 < "$P/unsupported-ipc.patch"
patch -d "$S" -p1 < "$P/default-device-request.patch"
patch -d "$S" -p1 < "$P/transparent-text.patch"
patch -d "$S" -p1 < "$P/print.patch"
patch -d "$S" -p1 < "$P/blur-after-close.patch"
patch -d "$S" -p1 < "$P/zoomed-positioned-frame.patch"
patch -d "$S" -p1 < "$P/third-party-frame-blobs.patch"
patch -d "$S" -p1 < "$P/call-addresses.patch"
patch -d "$S" -p1 < "$P/session-storage.patch"
patch -d "$S" -p1 < "$P/looping-video.patch"
patch -d "$S" -p1 < "$P/closed-toplevel-accessible.patch"
patch -d "$S" -p1 < "$P/service-worker-update-cookies.patch"
patch -d "$S" -p1 < "$P/offscreen-opacity.patch"
patch -d "$S" -p1 < "$P/web-process-pid.patch"
patch -d "$S" -p1 < "$P/external-image.patch"
cmake -S "$S" -B "$T/build" -G Ninja -DPORT=WPE -DCMAKE_BUILD_TYPE=Release \
  -DCMAKE_INSTALL_PREFIX="$T/prefix" -DENABLE_WPE_PLATFORM=ON -DENABLE_WPE_LEGACY_API=OFF \
  -DENABLE_INTROSPECTION=OFF -DENABLE_DOCUMENTATION=OFF -DENABLE_SPEECH_SYNTHESIS=OFF \
  -DENABLE_BUBBLEWRAP_SANDBOX=ON -DENABLE_MINIBROWSER=ON \
  -DWPE_WEBGPU_PROTOTYPE="$P" -DWPE_WEBGPU_NATIVE_DIR="$T/native/debug"
cmake --build "$T/build" -j6 --target install
python prototypes/wpe-webgpu/probe_adapter.py --canvas --device "$T"
python prototypes/wpe-webgpu/probe_shared_memory.py --engine prototype "$T"
python prototypes/wpe-webgpu/probe_halcyon.py "$T"
```

`web-process-pid.patch` exposes the current main-frame process ID as the read-only `web-process-pid` property. The GLib API in this release exposes only the page ID. Remove this patch when WPE provides a public getter for the host PID without launching a process.

`offscreen-opacity.patch` is intended to stop opacity and color-only filter animations outside the viewport from scheduling continuous rendering on an otherwise unchanged page. During painting, the Skia compositor checks the projected bounds of accelerated leaf layers against the viewport before requesting another frame. Every animation must change only opacity or `filter`. Every filter keyframe must contain only basic component-transfer or color-matrix operations. The check excludes masks, children, replicas, preserved 3D, backdrop filters, local filter outsets and filtered ancestors. Use `--brightness` to include a brightness filter in the fixture. Run `python3 scripts/offscreen_animation_check.py OUT --binary PATH` on a private GLES2 seat to check offscreen activity, animation events and scroll resumption. It leaves WebCore animation deadlines unchanged. A scroll or layout update paints with the current animation time. Remove the patch and its build step when the upstream WPE WebKit version used for this build provides the same behavior, including animation event delivery and resumption on scroll into view.

The combined `--canvas --device` probe also checks JavaScript texture identity. Calling `destroy()` does not replace the current canvas texture within the same task. Unconfiguring and reconfiguring the canvas gives it a new texture.

For optional page-console diagnostics, apply `patch -d "$S" -p1 < "$P/probe-console.patch"` before building and set `WPE_WEBGPU_PROBE_CONSOLE=1` when launching the probe browser.

Do not set `ENABLE_WEBGPU=ON` to select the Linux backend: in this upstream tree that switch builds the separate Apple WebGPU library. The prototype uses WebCore's existing WebGPU DOM and WebKit's GPU process instead. Only the patched engine changes the default runtime feature. The release browser continues to use its normal engine unless launched explicitly against the test build.

## Build the Halcyon image for RM

Use the source, native library and patches above with a fresh CMake build directory. Replace `-DCMAKE_INSTALL_PREFIX="$T/prefix"` with `-DCMAKE_INSTALL_PREFIX=/home/osso/.local/libexec/browser/halcyon -DUSE_LIBBACKTRACE=OFF`. WebKit compiles its process and sandbox paths into the release library. `WEBKIT_EXEC_PATH` is only available in developer builds. Changing the install directory after compilation does not relocate these paths.

Use `DESTDIR="$T/image" cmake --build "$T/build" -j5 --target install` to write the image under the checkout, not to the live prefix. The [RM desktop build](../../docs/specs/browser.md#rm-deployment) takes the engine files from `target/halcyon-engine/image/home/osso/.local/libexec/browser/halcyon/`. The local probes above still use `$T/prefix` and do not deploy Browser.

### WebRTC

The image also needs `-DENABLE_WEB_RTC=ON -DUSE_GSTREAMER_WEBRTC=ON -DUSE_LIBRICE=ON`. Without LibRice, WebKit opens call sockets in the web process, whose sandbox has no network. Arch has no LibRice package, so build [LibRice](https://github.com/ystreet/librice) 0.4.3 first. Unpack the tag `v0.4.3` in `$T/librice-0.4.3`:

```sh
H=/home/osso/.local/libexec/browser/halcyon
cargo install cargo-c --locked --root "$T/tools" --target-dir "$T/tools/build"
cd "$T/librice-0.4.3"
PATH="$T/tools/bin:$PATH" cargo cinstall --release --locked -p rice-proto -p rice-io \
  --no-default-features --features rice-proto/openssl --library-type cdylib \
  --prefix "$H" --libdir "$H/lib" --destdir "$T/rice"
```

In both files of `$T/rice$H/lib/pkgconfig`, put `$T/rice` before the prefix, and set `PKG_CONFIG_PATH` to that directory for CMake. After the install step, copy `librice-io.so.0` and `librice-proto.so.0` from `$T/rice$H/lib` to `$T/image$H/lib`; `deploy.sh` takes them from there.

## Offscreen texture test

The texture slice supports single-layer, single-mip, single-sample 2D RGBA8/BGRA8 unorm, RGBA8 unorm-sRGB and RGBA16float textures. BGRA8 unorm-sRGB is also supported as an ordinary texture and render target. Canvas textures may declare the matching sRGB view; ordinary textures do not declare alternate view formats. Views are full 2D views with one mip, one layer and all aspects.

Rust tests clear offscreen textures and read their pixels back. The opt-in WebCore device test submits one-shot buffer and texture copy commands through the native queue. It uploads a 3×2 image, changes one texel, and checks two selected texels at distinct buffer offsets with their neighbors untouched. These tests do not display a frame or expose a device to a page. To build and run the test after configuring above:

```sh
cmake --build "$T/build" -j6 --target WPEWebGPUDeviceTest
"$T/build/bin/WPEWebGPUDeviceTest"
```

## Private render test

Through `5f02e74`, the integrated `WPEWebGPUDeviceTest` built and exited 0 (`target/halcyon-engine/private-device-test.log`). It uses real native and WebCore WGSL modules, not a page device. The private device accepts the captured site's 31 explicitly requested core defaults: 29 maxima and two minimum alignments, with no optional features. The test rejects an unknown limit, `maxBufferSize` above 268435456, and `minStorageBufferOffsetAlignment` below 256. The private WebCore `Device` reports its actual granted `maxTextureDimension2D` of 8192 and `maxBufferSize` of 268435456, not the adapter values of 16384 and 2147483647.

The private WebCore `Device` test creates render pipelines through `createRenderPipelineAsync`, draws to an offscreen 4×2 BGRA8 texture, and reads one pixel: red `[0, 0, 255, 255]`, then green `[0, 255, 0, 255]`. It also observes destroyed-device loss and rejects a new view of the destroyed texture. This is separate from the WPE compositor test below and does not exercise JavaScript, a page canvas, or Halcyon.

At the time of that test, its private pipeline distinguished automatic layout from an explicit pipeline layout, including an explicit empty layout; explicit layouts use device-owned native bind group layout handles. A shader binding missing from an explicit layout is rejected. That test covered no vertex buffers or depth/stencil, and one supported color target with all channels enabled. Primitive state is triangle-list, CCW, no culling or unclipped depth; multisampling is count 1, full mask, without alpha-to-coverage. That test covered absent or replace blend (Add/One/Zero). Shader modules must be live and device-owned, with no constants; entry points may be omitted for native selection or supplied as nonempty names. Other pipeline states are rejected.

That test covered one color attachment with clear/store, optional finite clear color, and no depth/stencil, resolve target, depth slice or queries. It covered a clear alone or one non-indexed, non-instanced draw after setting a device-owned pipeline. In [the pass test](webcore/WPEWebGPURenderPassTest.cpp), an 8×4 RGBA8 target is cleared cyan and a magenta triangle is drawn. Readback checks `(0, 2)` is magenta `[255, 0, 255, 255]` and `(7, 2)` remains cyan `[0, 255, 255, 255]`; a separate clear-only pass checks the first pixel becomes cyan. These are selected-pixel checks, not a full-image comparison. The [native ABI control](webcore/WPEWebGPUPipelineTest.cpp) checks red and blue at opposite samples, green at both samples with a second shader, and zero bytes with no vertices. A separate WebCore pipeline test uses a native draw and reads back green `[0, 255, 0, 255]`.

The private device test also exercises the command-error startup sequence: typed invalid command objects can be returned while error reporting is paused, and later use or submission produces validation errors. The saved `target/halcyon-engine/device-bootstrap-test.log` and `device-layout-test.log` both record exit 0; the latter includes the explicit-layout missing-binding validation error. These are private tests, not public device access.

This private test does not itself establish page device access or page canvas presentation. Separate page evidence follows below. No deployment is claimed.

## Private WebCore-to-WPE presentation

After the build configuration above, build the private C++ frame test and the standalone presenter, then run the compositor probe from the repository root:

```sh
cmake --build "$T/build" -j6 --target WPEWebGPUFrameTest
make -C prototypes/wpe-webgpu/wpe-present
python prototypes/wpe-webgpu/probe_presented_frame.py --render-node /dev/dri/renderD128 --format bgra8
python prototypes/wpe-webgpu/probe_presented_frame.py --render-node /dev/dri/renderD128 --format rgba8
```

This uses the configured WebKit/WebCore build and native Rust library above, WPEPlatform Wayland and libdrm development libraries, a Vulkan/GBM-capable render node, Python Pillow, and the private seat tools (including cage, Niri and grim). The frame test uses the committed WebCore surface backing, not a page canvas. The probe launches the test and presenter inside a private compositor; it does not deploy anything.

Presentable DMA-BUF textures support `COPY_SRC` for readback before export. The private executable submits WebCore render passes to two distinct DMA-BUF-backed textures, copies each texture's center texel to a buffer, and checks format-ordered bytes and untouched guard bytes before exporting that same allocation to the [WPE presenter](wpe-present/README.md). The control center is `[255, 0, 255, 255]` in both formats; the pattern center is `[0, 255, 255, 255]` for BGRA8 and `[255, 255, 0, 255]` for RGBA8. The probe also rejects stale copies after export.

The saved probes are `target/wpe-visible-bgra8-ur_gn8fr` (BGRA8, DRM fourcc `AR24`) and `target/wpe-visible-rgba8-qzom6nvx` (RGBA8, `AB24`). Each `app.log` reports that the byte and guard checks passed, two distinct frames were exported, stale copies were rejected, and the presenter exited successfully; the logs do not print the readback bytes. Each `frames.json` records both 96×64 captures in the same presenter window and identifies the producer as `target/halcyon-engine/build/bin/WPEWebGPUFrameTest` and its native library as `target/halcyon-engine/native/debug/libwpe_webgpu_native.so`. The probe checks each captured frame against the complete expected image; the PNG captures alone do not establish the source byte layout. This joins the render and presentation path; the earlier [standalone Rust producer](dmabuf-frame/README.md) was a separate proof. This private executable is not JavaScript, DOM canvas, a browser/engine process, or the actual site. Queue access is exclusive and synchronization is synchronous; export is one-way, with no reacquire or reuse. It does not prove scanout or absence of driver-internal copies, and is not a public deployment.

## Unconfigured JavaScript canvas contexts

`--canvas` requires both page canvas checks. For the worker, inspect `worker.status`: `tested` means the worker ran the unconfigured canvas check (inspect `worker.surface` for its observations), `unavailable` means the page had no `Worker` constructor, and `unsupported` means the worker lacked `OffscreenCanvas` or `GPUCanvasContext`. The last two statuses do not fail the probe. `worker.capabilities.webgpu` records whether `navigator.gpu` was present; the probe requests an adapter only on the page, not in the worker.

The saved `target/halcyon-engine/offscreen-canvas-probe.json` records actual JavaScript checks for an HTML canvas, an OffscreenCanvas, and an OffscreenCanvas in a worker. Each returned a `GPUCanvasContext`, preserved canvas identity and repeated context identity, and excluded a competing 2D context. Before and after `unconfigure()`, configuration was absent and `getCurrentTexture()` raised `InvalidStateError`. This was the `--canvas` control from before the device factory was connected; it expected `requestDevice()` to reject. It does not prove successful configuration, DOM pixels, or an OffscreenCanvas placeholder CPU copy.

## Page device and trusted click

`target/halcyon-engine/page-device-validated.json` records a real JavaScript device with `maxTextureDimension2D=8192` and `maxBufferSize=268435456`. Two buffer transfers retained their guard bytes. Between transfers, an invalid descriptor produced `GPUValidationError`. The GPU PID and recorded sandbox checks were unchanged. In a separate run of `scripts/fixtures/webgpu-render.html`, the page read back red then green from its current canvas texture. The 9×9 compositor sample changed from red to green after the harness clicked the canvas (`target/halcyon-engine/dom-render-tsdmz9ey`). In the separate sRGB fixture run `target/halcyon-engine/dom-srgb-7hfdzt5e`, the saved before and after screenshots contain 40,960 pixels of `[137, 0, 0]` and `[0, 137, 0]`, respectively. These are local fixture observations, not public-site results.

## Acceptance

1. Native only: `cargo test --manifest-path "$P/native/Cargo.toml" --locked --target-dir "$T/native"` requests a real hardware adapter and device.
2. Engine: a page in an isolated browser must obtain an adapter and device. Verify the library loaded by the UI and the child processes; success in an external browser does not count.
3. Rendering: `scripts/webgpu_render_check.py` requires GPU readback and visible canvas pixels to change after a trusted click. Do not count adapter discovery as a rendering pass.
4. Site: load the public Halcyon homepage in the same isolated build and verify that it renders and responds to input. Do not deploy an adapter-only implementation.

## Capability matrix

The page-level adapter probe passed on the Radeon 890M: `maxTextureDimension2D=16384`, `maxBufferSize=2147483647`. The browser, web process, network process and GPU process all mapped the prototype WPE library.

**Public-site acceptance:** `target/halcyon-engine/halcyon-public-tw1sqta3/` records the release browser using the private WPE engine on the public Halcyon homepage. `home.png`, `scrolled.png` and `return.png` show the homepage, the lower examples, and the return to the top. `interaction.json` records wheel steps `[8, -8]`, OCR for each state, and the same GPU PID and sandbox observations before and after. `app.log` records the homepage navigation and the HTML WebGPU canvas handing a 1073×676 AR24 DMA-BUF to the display delegate. The public probe requires this handoff as well as the visible changes. This is a render and wheel-interaction pass for this site and run, not proof of all site features, full WebGPU support, or a daily deployment. Earlier loading and pipeline-rejection captures are historical and predate this result. These artifacts are local, not tracked fixtures.

Run `probe_adapter.py` before testing a public page in the prototype. The unpatched GPU launcher shared the browser's mount, PID and network namespaces and had `Seccomp: 0`. With `gpu-sandbox.patch`, the probe still obtained an adapter and verified separate namespaces, `Seccomp: 2`, `NoNewPrivs: 1`, a hidden private-profile marker, and a render node without a primary display node. These checks are not a full sandbox security audit.

| Capability | Evidence and status |
| --- | --- |
| Native adapter and device | `native/src/lib.rs` implements Vulkan hardware adapter selection and native device/queue creation; its test includes buffer copy and readback. This does not establish page access. |
| Page adapter and device | The `--device` loopback probe creates a real page device through WebKit GPU IPC. The GPU process selects the DRM render node for that physical adapter. Error resources remain invalid: they preserve stream object IDs but cannot execute commands. |
| GPU frame transport | The private WebCore frame test renders into DMA-BUF allocations and passes those allocations to the [WPE presenter](wpe-present/README.md); the [probe](probe_presented_frame.py) captured both frames in one window after same-allocation center-texel readback and stale-copy rejection (`target/wpe-visible-bgra8-ur_gn8fr` and `target/wpe-visible-rgba8-qzom6nvx`). The earlier [Rust producer](dmabuf-frame/README.md) and [EGL consumer](dmabuf-consumer/README.md) are separate tests. The separate DOM acceptance test uses the canvas surface rather than this test presenter. |
| Canvas and presentation | WPE canvas configuration accepts RGBA8/BGRA8 unorm with zero or one matching sRGB view, opaque alpha, sRGB color space, standard tone mapping, render-attachment usage and optional copy-source usage. Canvas IPC carries configuration, drawing-buffer size, display-buffer attributes, current-texture retrieval and destruction. The private frame test is separate from JavaScript; the local DOM fixture evidence is described above. Neither proves an OffscreenCanvas placeholder CPU copy; the separate public-site run above demonstrates rendering and wheel interaction. |
| Layouts and samplers | The private pipeline supports automatic and explicit layouts, including an explicit empty layout; the saved device-layout test records rejection of a missing binding. Current WebCore code creates real native-backed bind groups. Samplers accept clamp-to-edge, repeat and mirror-repeat addressing, nearest or linear filtering, and optional comparison; LOD clamps and anisotropy pass through. The public-site run above provides separate render and interaction evidence. |
| Render commands and textures | The supported slice includes vertex and instance inputs `Float32`, `Float32x2`, `Float32x4`, and `Uint32`; replace and premultiplied blending; ordered multiple indexed and non-indexed render commands; load/store operations; 2D texture copies; and ordinary BGRA8 unorm-sRGB render targets. This is a limited subset, not complete WebGPU. |
| Site startup | Upstream WebKit change `104506cdb2c4` enables shared memory in a web process created for an isolated browsing context group. The isolated page observed its dedicated worker change `[3, 11, -7]` to `[3, 28, -7]`. The ordinary page and its worker had no `SharedArrayBuffer` constructor before or after isolated navigation. The public-site run above rendered and responded to wheel input. No deployment is claimed. |
| Site workload | A separate Chromium/Vulkan control observed the live homepage request HTML and offscreen WebGPU contexts, create 19 render pipelines, use indexed and non-indexed draws, copy between buffers and between textures, and call `GPUQueue.submit()` 372 times during one startup sample. These counts are not stable thresholds. They show why returning a canvas object or hard-coding a colored frame cannot fix this page. A newer Chromium control capture, `target/halcyon-engine/halcyon-descriptors-2rh0yri5/descriptors.json`, records 31 explicitly named required limits, no optional features, and configure calls for `rgba16float` and `rgba8unorm`. It does not prove both configurations succeeded and is not WPE evidence. The control is not a WPE rendering or input pass. |
