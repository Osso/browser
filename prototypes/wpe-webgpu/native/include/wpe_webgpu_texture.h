#ifndef WPE_WEBGPU_TEXTURE_H
#define WPE_WEBGPU_TEXTURE_H

#include "wpe_webgpu_native.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct wpe_webgpu_texture wpe_webgpu_texture;
typedef struct wpe_webgpu_texture_view wpe_webgpu_texture_view;

enum {
    WPE_WEBGPU_TEXTURE_DIMENSION_2D = 2,
    WPE_WEBGPU_TEXTURE_FORMAT_RGBA8_UNORM = 1,
    WPE_WEBGPU_TEXTURE_FORMAT_BGRA8_UNORM = 2,
    WPE_WEBGPU_TEXTURE_FORMAT_RGBA8_UNORM_SRGB = 3,
    WPE_WEBGPU_TEXTURE_FORMAT_RGBA16_FLOAT = 4,
    WPE_WEBGPU_TEXTURE_FORMAT_BGRA8_UNORM_SRGB = 5
};

/* Usage bits match WebGPU GPUTextureUsage. Only these four bits are supported. */
enum {
    WPE_WEBGPU_TEXTURE_COPY_SRC = 0x01,
    WPE_WEBGPU_TEXTURE_COPY_DST = 0x02,
    WPE_WEBGPU_TEXTURE_BINDING = 0x04,
    WPE_WEBGPU_TEXTURE_RENDER_ATTACHMENT = 0x10
};

typedef struct wpe_webgpu_texture_descriptor {
    uint32_t width;
    uint32_t height;
    uint32_t depth_or_array_layers;
    uint32_t mip_level_count;
    uint32_t sample_count;
    uint32_t dimension;
    uint32_t format;
    uint32_t usage;
} wpe_webgpu_texture_descriptor;

/* NULL on failure or unsupported descriptor: nonzero width and height within
 * device limits, dimension 2D, one layer/mip/sample, one of the formats
 * above, and nonzero supported usage only. Ordinary textures do not declare
 * alternate view formats. The descriptor is borrowed for the call only. The texture retains
 * a native device reference independently of the caller's device handle. */
wpe_webgpu_texture *wpe_webgpu_texture_create(const wpe_webgpu_device *, const wpe_webgpu_texture_descriptor *);

/* Checks the same descriptor constraints against the supplied device limits
 * without allocation. Does not guarantee creation succeeds (e.g. device loss
 * or insufficient memory). Returns false for NULL or unsupported descriptors. */
bool wpe_webgpu_texture_descriptor_supported(const wpe_webgpu_device *, const wpe_webgpu_texture_descriptor *);

/* Creates an owning default view of the full texture, in its original format.
 * NULL on failure, including when the texture has been destroyed. The view
 * retains the native texture; releasing the texture handle does not destroy it. */
wpe_webgpu_texture_view *wpe_webgpu_texture_create_view(const wpe_webgpu_texture *);

/* Like the default view, but explicitly selects the original format or an
 * alternate format declared at texture creation. NULL for any other format. */
wpe_webgpu_texture_view *wpe_webgpu_texture_create_view_with_format(const wpe_webgpu_texture *, uint32_t format);

/* Destroy invalidates the resource (including its views), not the owning
 * handle. Destroy is idempotent. Release consumes the handle exactly once;
 * releasing a texture handle does not implicitly destroy the resource.
 * NULL is a no-op. Serialize operations on a texture and its views, and never
 * use a handle after release. */
void wpe_webgpu_texture_destroy(wpe_webgpu_texture *);
void wpe_webgpu_texture_release(wpe_webgpu_texture *);
void wpe_webgpu_texture_view_release(wpe_webgpu_texture_view *);

#ifdef __cplusplus
}
#endif

#endif /* WPE_WEBGPU_TEXTURE_H */
