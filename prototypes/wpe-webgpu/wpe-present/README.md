# Standalone WPE Wayland DMA-BUF presenter

Build from the repository root against the installed WPEPlatform Wayland and
libdrm development libraries:

```sh
make -C prototypes/wpe-webgpu/wpe-present
```

The executable is `target/wpe-present/present`. It takes exactly the
[DMA-BUF consumer arguments](../dmabuf-consumer/README.md#producer-contract):

```text
present RENDER_FD DMA_FD FOURCC WIDTH HEIGHT STRIDE OFFSET MODIFIER RRGGBBAA
```

The producer verifies single-plane metadata for AB24 (RGBA8) or AR24 (BGRA8),
completes all GPU writes and retains the allocation until the presenter exits.
Both inherited descriptors must be valid; the presenter validates the render
node but does not open a graphics device. It duplicates the DMA-BUF descriptor
and transfers ownership of the duplicate to `wpe_buffer_dma_buf_new()`. The
original producer bytes, stride, offset and modifier are unchanged. The final
pixel expectation is validated as a number but not used by the presenter.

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

The presenter calls `wpe_view_render_buffer()` once. In the signal handler for
`buffer-rendered`, it connects to the harness socket, prints `READY` on stdout,
and sends the bytes `READY\n`. The harness captures the actual private compositor
output and checks its pixels before replying `OK\n` on the same connection.
The presenter keeps the view and buffer alive until it receives this reply.
The initial display/presentation phase and the acknowledgment phase each have a
15-second deadline. The presenter does not start, stop, or configure any
compositor or system service.

Exit status: `0` after acknowledgment, `2` for invalid arguments or endpoints,
`3` for a WPE or handshake failure, and `124` for a deadline exceeded.

The signal and acknowledgment prove only that the private harness allowed the
presentation to finish. The harness must verify actual compositor output to
establish displayed pixel correctness. This is not a browser, JavaScript,
WebKit canvas integration, or proof of compositor scanout without internal
copies.
