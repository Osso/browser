#ifndef WPE_WEBGPU_DMABUF_H
#define WPE_WEBGPU_DMABUF_H

#include "wpe_webgpu_texture.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct wpe_webgpu_dmabuf_frame {
    int fd;
    uint32_t format, width, height, offset, stride;
    uint64_t modifier;
} wpe_webgpu_dmabuf_frame;

/* Private native API only. The trusted caller supplies a borrowed, read/write
 * DRM render-node fd. It must match the selected physical Vulkan adapter.
 * The device duplicates this fd and uses the normal device destruction API.
 * All operations on this device, its queue and resources must be serialized. */
wpe_webgpu_device *wpe_webgpu_dmabuf_device_create(const wpe_webgpu_adapter *, int render_fd);

/* Opens and owns the selected physical Vulkan adapter's DRM render node.
 * Returns NULL for a NULL or incompatible adapter, or if its render node
 * cannot be opened and validated. No primary node or alternate adapter is used.
 * The same serialization and destruction requirements apply. */
wpe_webgpu_device *wpe_webgpu_dmabuf_device_create_for_adapter(const wpe_webgpu_adapter *);

/* False for NULL, ordinary devices and native device loss. */
bool wpe_webgpu_dmabuf_device_is_live(const wpe_webgpu_device *);

/* Allocates a single-plane linear buffer as a 2D texture with one layer, one
 * mip level and one sample. Format must be WPE_WEBGPU_TEXTURE_FORMAT_RGBA8_UNORM
 * (DRM_FORMAT_ABGR8888 / AB24) or WPE_WEBGPU_TEXTURE_FORMAT_BGRA8_UNORM
 * (DRM_FORMAT_ARGB8888 / AR24). Usage must be WPE_WEBGPU_TEXTURE_RENDER_ATTACHMENT,
 * optionally with WPE_WEBGPU_TEXTURE_COPY_SRC. Returns NULL on failure, including
 * unsupported formats or a non-presentation device. Use the normal texture/view ABI. */
wpe_webgpu_texture *wpe_webgpu_dmabuf_texture_create(const wpe_webgpu_device *, uint32_t width, uint32_t height, uint32_t usage, uint32_t format);

/* Same linear storage and export format, with optional explicit sRGB views.
 * view_format must be 0 (none) or the matching RGBA8/BGRA8_UNORM_SRGB peer.
 * The default view still uses the original linear format. */
wpe_webgpu_texture *wpe_webgpu_dmabuf_texture_create_with_view_format(const wpe_webgpu_device *, uint32_t width, uint32_t height, uint32_t usage, uint32_t format, uint32_t view_format);

/* True only for an unexported, undestroyed target owned by this live device. */
bool wpe_webgpu_dmabuf_texture_is_live(const wpe_webgpu_device *, const wpe_webgpu_texture *);

/* Trusted internal one-way handoff. Requires a successfully submitted stored
 * color pass on this target. A copy-only submission does not qualify. Waits
 * for queue completion, releases Vulkan ownership to the foreign queue and
 * destroys the texture.
 * The caller must exclusively own the queue throughout this operation. On
 * success, out receives an owning CLOEXEC fd (caller closes it), dimensions,
 * DRM format, byte stride/offset and modifier. On failure, out is untouched;
 * once the handoff begins, the texture is invalidated even on failure.
 * The texture and all views remain releasable but cannot be used again.
 * Never overwrite an out struct containing an fd that is still owned. */
bool wpe_webgpu_dmabuf_texture_export_after_render(const wpe_webgpu_device *, wpe_webgpu_texture *, wpe_webgpu_dmabuf_frame *out);

#ifdef __cplusplus
}
#endif

#endif /* WPE_WEBGPU_DMABUF_H */
