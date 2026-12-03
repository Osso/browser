# Hardware dma-buf frame proof

Standalone Linux producer harness. It does not build or load WebKit, change a sandbox, or use a browser profile. Its optional consumer can open a window. Run as an ordinary user with access to a DRM render node. No primary DRM device or display master is needed.

## Run

From the repository root, with the local Cargo cache, Mesa/Vulkan drivers, C compiler, and GBM, libdrm, EGL and GLES development headers/libraries:

```sh
cargo run --offline --locked \
  --manifest-path prototypes/wpe-webgpu/dmabuf-frame/Cargo.toml \
  --target-dir target/halcyon-engine/dmabuf-frame \
  -- /dev/dri/renderD128
```

For an independent process test, add the path to the separately built `dmabuf-consumer` executable:

```sh
cargo run --offline --locked \
  --manifest-path prototypes/wpe-webgpu/dmabuf-frame/Cargo.toml \
  --target-dir target/halcyon-engine/dmabuf-frame \
  -- /dev/dri/renderD128 target/dmabuf-consumer/consumer
```

The producer executes the consumer twice before its own EGL readback. For each consumer it opens a fresh `O_RDWR | O_CLOEXEC` render-node fd and checks the same DRM major/minor as the producer, rather than duplicating the producer's DRM file description. It also duplicates the dma-buf fd. Only in the child, before `exec`, are the two close-on-exec flags cleared. The parent waits for exit status zero. The executable protocol is:

```text
CONSUMER RENDER_FD DMA_FD FOURCC WIDTH HEIGHT STRIDE OFFSET MODIFIER 0xRRGGBBAA
```

The expected center pixel is magenta for the clear control and yellow for the quadrant frame. Fd numbers printed by the harness are process-local, not handles that another shell can open by number.

For a two-frame presentation test, use a pair-capable presenter:

```sh
cargo run --offline --locked \
  --manifest-path prototypes/wpe-webgpu/dmabuf-frame/Cargo.toml \
  --target-dir target/halcyon-engine/dmabuf-frame \
  -- /dev/dri/renderD128 --present-pair target/wpe-present/present
```

This mode launches the program once, with the following executable protocol (no expected-color argument):

```text
present RENDER_FD FIRST_DMA_FD SECOND_DMA_FD FOURCC WIDTH HEIGHT STRIDE OFFSET MODIFIER
```

The first frame is the opaque magenta control; the second is the quadrant pattern. Both frames have completed GPU rendering and ownership release before launch. The producer rejects different layouts or matching DMA-BUF device/inode identities. Both frames use the same DRM render node, with a fresh independent open for the presenter. As in single-frame mode, only the child clears close-on-exec on its inherited descriptors. The producer retains both original allocations until the presenter exits, then checks every pixel of both frames and rechecks the control. A successful child exit alone does not establish same-window presentation; the private compositor harness must check both displayed frames.

## Interfaces and ownership

`frame.h` defines the local C ABI used by the Rust producer:

- `open_render_node(path, &major, &minor)` returns an owning, close-on-exec render fd or `-1`.
- `allocate_frame(render_fd, width, height, &metadata)` returns an owning opaque `struct frame *` or `NULL`. Metadata contains a **borrowed** dma-buf fd, DRM fourcc, width, height, plane 0 offset, stride and 64-bit modifier. The render fd must outlive the frame.
- `destroy_frame(frame)` closes its dma-buf and releases the GBM objects. Duplicate the dma-buf fd for another owner before destruction.
- `egl_read_frame(render_fd, &metadata, pixels)` imports the completed frame into an EGLImage on the same device, attaches it to a GLES framebuffer, and reads RGBA bytes into `width * height * 4` caller-owned bytes. Returns `0` on success; neither fd transfers ownership.

`src/vulkan.rs` uses these exact pinned wgpu 30.0.2 interfaces:

1. Select an integrated/discrete Vulkan adapter with `Features::VULKAN_EXTERNAL_MEMORY_DMA_BUF`. Match `VkPhysicalDeviceDrmPropertiesEXT` render major/minor to the opened render node. Require `VK_EXT_queue_family_foreign`; enable it with HAL `Adapter::open_with_callback`, then wrap the device and queue with `Adapter::create_device_from_hal::<Vulkan>`.
2. GBM allocates a single-plane linear `DRM_FORMAT_ABGR8888` (`AB24`, byte layout RGBA on little-endian Linux). Import an owned duplicate via `hal::vulkan::Device::texture_from_dmabuf_fd(fd, &hal_desc, modifier, stride, offset)`. The HAL consumes that fd. Wrap it with `Device::create_texture_from_hal::<Vulkan>(texture, &desc, TextureUses::UNINITIALIZED)`, using `Rgba8Unorm` and render-attachment usage.
3. Render by wgpu into the imported texture, submit, and poll the submission. Then on the same, exclusively accessed native Vulkan queue, issue an image ownership release from the Vulkan queue family to `VK_QUEUE_FAMILY_FOREIGN_EXT`, transitioning `COLOR_ATTACHMENT_OPTIMAL` to `GENERAL`. Wait for that queue to finish. Do not submit any further wgpu use of the released texture; the wgpu tracker does not know about the raw Vulkan barrier. The producer can drop the Vulkan texture while the GBM frame keeps the memory alive.

An EGL consumer can import the fd and metadata via `eglCreateImage(..., EGL_LINUX_DMA_BUF_EXT, ...)` with the explicit plane and modifier attributes (see `frame.c`). In the local WPE 2.54.3 source, `WPEBufferDMABuf.h` declares `wpe_buffer_dma_buf_new(display, width, height, format, planeCount, fds, offsets, strides, modifier)`; it takes ownership of the supplied fds, so pass an owning duplicate and one plane. The [standalone WPEPlatform Wayland presenter](../wpe-present/README.md) uses this API; it is not a WebKit DOM or browser canvas presentation path.

## WPE presentation probe

The earlier `target/wpe-visible-yjd5pie3` smoke used this standalone Rust producer. The current [private compositor probe](../probe_presented_frame.py) instead runs the private C++ `WPEWebGPUFrameTest`, which renders through WebCore and exports those same DMA-BUF allocations to the [presenter](../wpe-present/README.md). See the [build and run instructions](../README.md#private-webcore-to-wpe-presentation). `target/wpe-visible-ptn57ecl` matched all 6,144 pixels of each 96×64 frame in the same window. The EGL consumer above remains a separate test.

This is not JavaScript, DOM canvas, or an engine process. The handoff uses exclusive queue access and synchronous completion, is one-way, and does not reacquire or reuse the textures. It does not prove site rendering, scanout, or the absence of driver-internal copies; no public deployment is claimed.

## Verification and limits

VERIFIED on this host with `/dev/dri/renderD128` (226:128), AMD Radeon 890M, RADV and radeonsi, Mesa 26.3.1: both producer allocations were 96×64, fourcc `875708993` (`AB24`), offset 0, stride 512, modifier 0 (`LINEAR`). The separate executable sampled magenta `0xff00ffff` and yellow `0xffff00ff` through EGL/GLES and exited zero both times. The standalone EGL test then compared **every pixel**: 6,144 opaque magenta pixels in the control, 6,144 pixels in a WGSL red/green/blue/yellow quadrant pattern, and all 6,144 control pixels again unchanged. The in-process consumer requires EGL to report the matching non-software DRM render node; it rejects software renderers. No wgpu CPU readback or staging upload is involved.

This proves a direct shared allocation handoff and actual GPU-produced contents, not a measurement of driver-internal copies or compositor scanout. The EGL readback and the independent consumer's sampling render are verification operations, not a zero-copy display path. Only this hardware/driver, linear single-plane RGBA8, fixed dimensions, one mip and one sample were tested. No BGRA8, tiled/compressed modifiers, format negotiation, resizing, fence fd propagation, asynchronous scheduling, reuse/acquire back to Vulkan, IPC fd transport, or WebKit DOM/canvas binding is proven. The queue-wide wait is deliberately synchronous and not a production frame scheduler. The independent test uses inherited fds, not untrusted metadata or cross-process sandbox changes.

Dependencies: pinned `wgpu`/its re-exported HAL for Vulkan and WGSL rendering; `ash` (same version as wgpu-hal) for DRM identity query and explicit ownership release; `pollster` for adapter enumeration; `libc` (already in the wgpu lock graph) for child-only fd inheritance; `cc` for the small GBM/EGL C bridge. The lockfile starts from the existing native prototype's local pinned dependency graph. No window toolkit, GBM Rust wrapper, EGL Rust wrapper, or extra graphics backend is needed.
