# Standalone WPE Wayland DMA-BUF presenter

Build from the repository root against the installed WPEPlatform Wayland and
libdrm development libraries:

```sh
make -C prototypes/wpe-webgpu/wpe-present
```

The executable is `target/wpe-present/present`. It accepts two completed frames
with common [DMA-BUF geometry](../dmabuf-consumer/README.md#producer-contract):

```text
present RENDER_FD FIRST_DMA_FD SECOND_DMA_FD FOURCC WIDTH HEIGHT STRIDE OFFSET MODIFIER
```

The producer verifies identical single-plane metadata for AB24 (RGBA8) or AR24
(BGRA8), completes all GPU writes to two distinct allocations, and retains both
allocations until the presenter exits. All three inherited descriptors must be
valid and distinct. The presenter validates the render node but does not open
a graphics device. It duplicates each DMA-BUF descriptor and transfers ownership
of each duplicate to a separate `wpe_buffer_dma_buf_new()` buffer. The original
producer bytes, stride, offset and modifier are unchanged.

## Private harness

The caller starts and owns a private Wayland compositor and acknowledgment
server before launching the producer/presenter. Set these environment variables
for the presenter (or inherit them from the producer):

- `WAYLAND_DISPLAY`: explicit private Wayland socket path, absolute or a socket
  name under an explicit `XDG_RUNTIME_DIR`. No default display is selected.
  `WAYLAND_SOCKET` must be unset.
- `WPE_PRESENT_SOCKET`: absolute path to a unique listening AF_UNIX/SOCK_STREAM
  socket in the test-owned profile directory. Both sockets must exist, have the
  current UID as owner, and have different paths.

Use a scale-1 output. The presenter requests a normal toplevel with exactly the
source pixel dimensions; if the compositor maximizes it or makes it fullscreen,
its configured view size must match the source. There is no viewport scaling,
resampling, CPU readback, or test painting.

The presenter calls `wpe_view_render_buffer()` twice on the same WPE view,
toplevel and Wayland surface. For each frame it requires a `buffer-rendered`
signal for that specific WPE buffer; an unexpected or duplicate signal fails
the test. After the signal and render call have returned, it opens a new harness
connection, prints `READY` on stdout, and sends `READY\n`. The harness captures
the actual private compositor output and checks the frame's pixels before
replying `OK\n` on that connection. Only after the first acknowledgment does
the presenter submit the second frame. Both buffer references and the view stay
alive until both acknowledgments arrive. Display setup, each render phase and
each acknowledgment phase have 15-second deadlines. The presenter does not
start, stop, or configure any compositor or system service.

Exit status: `0` after both acknowledgments, `2` for invalid arguments or endpoints,
`3` for a WPE or handshake failure, and `124` for a deadline exceeded.

The earlier `target/wpe-visible-yjd5pie3` smoke used the standalone Rust
producer. The current [probe](../probe_presented_frame.py) uses the private C++
`WPEWebGPUFrameTest`: WebCore render passes write the same two distinct DMA-BUF
allocations passed to this presenter. `target/wpe-visible-ptn57ecl` matched all
6,144 pixels of each 96×64 frame in the same window. See the [build and run
instructions](../README.md#private-webcore-to-wpe-presentation). The independent
EGL consumer is a separate test. The handoff uses exclusive queue access and
synchronous completion, is one-way, and does not reacquire or reuse textures.
This is not site rendering or an engine process; no public deployment is claimed.

The signal and acknowledgment prove only that the private harness allowed the
presentation to finish. The harness must verify actual compositor output to
establish displayed pixel correctness. This is not a browser, JavaScript,
WebKit canvas integration, or proof of compositor scanout without internal
copies.
