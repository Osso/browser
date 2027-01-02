#ifndef WPE_WEBGPU_TEXTURE_H
#define WPE_WEBGPU_TEXTURE_H

#include "wpe_webgpu_native.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct wpe_webgpu_texture wpe_webgpu_texture;
typedef struct wpe_webgpu_texture_view wpe_webgpu_texture_view;

/* Usage bits match WebGPU GPUTextureUsage. */
enum {
    WPE_WEBGPU_TEXTURE_COPY_SRC = 0x01,
    WPE_WEBGPU_TEXTURE_COPY_DST = 0x02,
    WPE_WEBGPU_TEXTURE_BINDING = 0x04,
    WPE_WEBGPU_TEXTURE_STORAGE_BINDING = 0x08,
    WPE_WEBGPU_TEXTURE_RENDER_ATTACHMENT = 0x10
};

typedef struct wpe_webgpu_extent {
    uint32_t width;
    uint32_t height;
    uint32_t depth_or_array_layers;
} wpe_webgpu_extent;

typedef struct wpe_webgpu_texture_descriptor {
    wpe_webgpu_extent size;
    uint32_t mip_level_count;
    uint32_t sample_count;
    uint32_t dimension;
    uint32_t format;
    uint32_t usage;
    const uint32_t *view_formats;
    size_t view_format_count;
} wpe_webgpu_texture_descriptor;

/* Format, dimension and counts can be absent. Usage 0 inherits the usage of
 * the texture. */
typedef struct wpe_webgpu_texture_view_descriptor {
    uint32_t format;
    uint32_t dimension;
    uint32_t usage;
    uint32_t aspect;
    uint32_t base_mip_level;
    uint32_t mip_level_count;
    uint32_t base_array_layer;
    uint32_t array_layer_count;
} wpe_webgpu_texture_view_descriptor;

/* One side of a copy. */
typedef struct wpe_webgpu_texture_copy {
    const wpe_webgpu_texture *texture;
    uint32_t mip_level;
    uint32_t x;
    uint32_t y;
    uint32_t z;
    uint32_t aspect;
} wpe_webgpu_texture_copy;

/* The counts can be absent. */
typedef struct wpe_webgpu_buffer_layout {
    uint64_t offset;
    uint32_t bytes_per_row;
    uint32_t rows_per_image;
} wpe_webgpu_buffer_layout;

/* NULL on failure. The descriptor is borrowed for the call only. The texture
 * retains a native device reference independently of the caller's device handle. */
wpe_webgpu_texture *wpe_webgpu_texture_create(const wpe_webgpu_device *, const wpe_webgpu_texture_descriptor *);

/* Creates an owning view, which retains the native texture. NULL on failure,
 * including when the texture has been destroyed. */
wpe_webgpu_texture_view *wpe_webgpu_texture_create_view(const wpe_webgpu_texture *, const wpe_webgpu_texture_view_descriptor *);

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
