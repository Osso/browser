# Standalone dma-buf consumer

This Linux test imports one completed, producer-owned dma-buf into an EGLImage,
attaches it to a GLES texture, samples one center texel into a separate RGBA8
framebuffer, and reads back one pixel. It requires EGL 1.5, GLES 3, GBM, libdrm,
`EGL_EXT_image_dma_buf_import`, `EGL_EXT_image_dma_buf_import_modifiers`, and
`GL_OES_EGL_image`. There is no window, browser, or website input.

From the repository root, build using the installed development libraries:

```
make -C prototypes/wpe-webgpu/dmabuf-consumer
```

## Producer contract

Execute `target/dmabuf-consumer/consumer` with these positional arguments:

```
consumer RENDER_FD DMA_FD FOURCC WIDTH HEIGHT STRIDE OFFSET MODIFIER RRGGBBAA
```

All arguments are unsigned decimal or `0x`-prefixed hexadecimal numbers.

| Argument | Meaning |
| --- | --- |
| `RENDER_FD` | Inherited, separately opened read/write DRM render-node FD for the GPU that will import the buffer. Do not duplicate the producer's GBM/EGL device FD. |
| `DMA_FD` | Inherited single-plane dma-buf FD; both FDs must be distinct and at least 3. |
| `FOURCC` | `0x34324241` (`DRM_FORMAT_ABGR8888`, RGBA byte order) or `0x34325241` (`DRM_FORMAT_ARGB8888`, BGRA byte order), on little-endian Linux. |
| `WIDTH`, `HEIGHT` | Pixel dimensions from 1 through 8192. |
| `STRIDE`, `OFFSET` | Plane zero pitch and offset in bytes, up to 2147483647; stride must be positive and for linear buffers at least `WIDTH * 4`. |
| `MODIFIER` | Exact unsigned 64-bit DRM format modifier, including `0` for linear. `DRM_FORMAT_MOD_INVALID` is rejected. Both 32-bit halves are passed to EGL. |
| `RRGGBBAA` | Expected center texel in logical RGBA byte order, packed as `0xRRGGBBAA` (not native memory order). |

The producer must verify that the metadata describes exactly one plane, keep
its buffer alive, and complete all writes before starting the consumer. For a
GPU producer, wait for rendering completion before exec. Open a separate DRM
render-node FD for the consumer, not a duplicate of the producer's device FD:
on the tested Mesa/AMD driver a shared open file description caused an EGL
context creation crash. Pass both FDs with close-on-exec disabled in the child; the consumer does not open a render node
itself, and its exit does not close the parent's copies. The sampled texel is
`(WIDTH / 2, HEIGHT / 2)` using integer division and GLES texture coordinates.
The comparison is exact, including alpha; no premultiplication or tolerance is
applied. Unsupported imports or modifiers fail, not fall back to another path.

Exit status:

- `0`: exact match, stdout `PASS rgba=0x........ expected=0x........`.
- `1`: pixel mismatch, stdout `FAIL rgba=0x........ expected=0x........`.
- `2`: invalid arguments or invalid inherited FD metadata, usage on stderr.
- `3`: EGL, GLES or GBM failure, diagnostic on stderr.
- `124`: ten-second consumer deadline (unless blocked in an uninterruptible kernel operation).

## Local fixture test

```
make -C prototypes/wpe-webgpu/dmabuf-consumer test
```

Override `RENDER_NODE` to select another existing render node. The fixture
allocates two real single-plane linear GBM buffers (ABGR8888 and ARGB8888),
checks their plane count and modifier, renders a nonuniform 17×11 pixel pattern
with GLES, waits for completion, and exports the actual descriptor and plane
metadata to a separate consumer process with its own render-node open file
description. The marked center has RGBA `0x2165c387` in both formats.
Each consumer must accept the correct pixel and reject a red/blue-swapped
expectation. The complete fixture test has a 45-second outer timeout.

A passing result proves **one synchronized dma-buf import, texture sampling,
and single-pixel readback** for each tested format/modifier on that GPU. It does
not prove Vulkan/WebGPU export, non-linear modifiers, continuous frame
transport, fences, buffer reuse, WPE compositor presentation, or live browser
rendering.
