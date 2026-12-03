#ifndef WPE_WEBGPU_VERTEX_PIPELINE_H
#define WPE_WEBGPU_VERTEX_PIPELINE_H

#include "wpe_webgpu_pipeline.h"

#ifdef __cplusplus
extern "C" {
#endif

enum {
    WPE_WEBGPU_VERTEX_FORMAT_FLOAT32 = 1,
    WPE_WEBGPU_VERTEX_FORMAT_FLOAT32X2 = 2,
    WPE_WEBGPU_VERTEX_FORMAT_FLOAT32X4 = 3,
    WPE_WEBGPU_VERTEX_FORMAT_UINT32 = 4,
};

typedef struct wpe_webgpu_vertex_attribute {
    uint32_t format;
    uint64_t offset;
    uint32_t shader_location;
} wpe_webgpu_vertex_attribute;

typedef struct wpe_webgpu_vertex_buffer_layout {
    uint64_t array_stride;
    bool per_instance;
    const wpe_webgpu_vertex_attribute *attributes;
    size_t attribute_count;
} wpe_webgpu_vertex_buffer_layout;

/* Same shader, layout and color target contract as the no-input entry.
 * Buffers are ordered by vertex buffer slot; each attribute uses one supported
 * WPE_WEBGPU_VERTEX_FORMAT_* value. Zero counts permit NULL spans, and all
 * arrays are borrowed for the call. Invalid descriptors return NULL.
 * premultiplied_blend selects source-over blending of premultiplied colors;
 * false replaces the destination color. */
wpe_webgpu_render_pipeline *wpe_webgpu_render_pipeline_create_with_inputs(const wpe_webgpu_device *,
    const wpe_webgpu_shader_module *vertex, const uint8_t *vertex_entry, size_t vertex_len,
    const wpe_webgpu_shader_module *fragment, const uint8_t *fragment_entry, size_t fragment_len,
    uint32_t format, const wpe_webgpu_pipeline_layout *layout,
    const wpe_webgpu_vertex_buffer_layout *buffers, size_t buffer_count, bool premultiplied_blend);

#ifdef __cplusplus
}
#endif
#endif
