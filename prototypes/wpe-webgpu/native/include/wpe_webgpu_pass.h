#ifndef WPE_WEBGPU_PASS_H
#define WPE_WEBGPU_PASS_H

#include "wpe_webgpu_command.h"

#ifdef __cplusplus
extern "C" {
#endif

/* Records draws for a render pass or for a render bundle. */
typedef struct wpe_webgpu_render_recorder wpe_webgpu_render_recorder;
typedef struct wpe_webgpu_render_bundle wpe_webgpu_render_bundle;

/* A NULL view is an empty slot. depth_slice can be absent, and resolve_target
 * can be NULL. */
typedef struct wpe_webgpu_color_attachment {
    const wpe_webgpu_texture_view *view;
    uint32_t depth_slice;
    const wpe_webgpu_texture_view *resolve_target;
    uint32_t load_op;
    uint32_t store_op;
    double clear[4];
} wpe_webgpu_color_attachment;

/* An aspect with absent operations is read-only. */
typedef struct wpe_webgpu_depth_stencil_attachment {
    const wpe_webgpu_texture_view *view;
    uint32_t depth_load_op;
    uint32_t depth_store_op;
    float depth_clear;
    uint32_t stencil_load_op;
    uint32_t stencil_store_op;
    uint32_t stencil_clear;
} wpe_webgpu_depth_stencil_attachment;

/* depth_stencil and occlusion_queries can be NULL. */
typedef struct wpe_webgpu_render_pass_descriptor {
    const wpe_webgpu_color_attachment *colors;
    size_t color_count;
    const wpe_webgpu_depth_stencil_attachment *depth_stencil;
    const wpe_webgpu_query_set *occlusion_queries;
} wpe_webgpu_render_pass_descriptor;

/* A color format can be absent for an empty slot, as can the depth format. */
typedef struct wpe_webgpu_render_bundle_descriptor {
    const uint32_t *color_formats;
    size_t color_format_count;
    uint32_t depth_stencil_format;
    bool depth_read_only;
    bool stencil_read_only;
    uint32_t sample_count;
} wpe_webgpu_render_bundle_descriptor;

/* The pass locks its command encoder until it ends. Descriptors and handles
 * are borrowed for the call, and the recorded commands retain their resources. */
wpe_webgpu_render_recorder *wpe_webgpu_render_pass_begin(wpe_webgpu_command_encoder *, const wpe_webgpu_render_pass_descriptor *);
bool wpe_webgpu_render_pass_end(wpe_webgpu_render_recorder *);
wpe_webgpu_render_recorder *wpe_webgpu_render_bundle_recorder_create(const wpe_webgpu_device *, const wpe_webgpu_render_bundle_descriptor *);
wpe_webgpu_render_bundle *wpe_webgpu_render_recorder_finish_bundle(wpe_webgpu_render_recorder *, const wpe_webgpu_device *);

/* For passes and bundles. A NULL group or vertex buffer clears the slot. */
bool wpe_webgpu_render_set_pipeline(wpe_webgpu_render_recorder *, const wpe_webgpu_render_pipeline *);
bool wpe_webgpu_render_set_bind_group(wpe_webgpu_render_recorder *, uint32_t index,
    const wpe_webgpu_bind_group *, const uint32_t *offsets, size_t count);
bool wpe_webgpu_render_set_vertex_buffer(wpe_webgpu_render_recorder *, uint32_t slot,
    const wpe_webgpu_buffer *, uint64_t offset, uint64_t size, bool has_size);
bool wpe_webgpu_render_set_index_buffer(wpe_webgpu_render_recorder *, const wpe_webgpu_buffer *,
    uint32_t format, uint64_t offset, uint64_t size, bool has_size);
bool wpe_webgpu_render_draw(wpe_webgpu_render_recorder *, uint32_t vertices, uint32_t instances,
    uint32_t first_vertex, uint32_t first_instance);
bool wpe_webgpu_render_draw_indexed(wpe_webgpu_render_recorder *, uint32_t indices, uint32_t instances,
    uint32_t first_index, int32_t base_vertex, uint32_t first_instance);
bool wpe_webgpu_render_draw_indirect(wpe_webgpu_render_recorder *, const wpe_webgpu_buffer *,
    uint64_t offset, bool indexed);

/* For passes only. */
bool wpe_webgpu_render_pass_set_viewport(wpe_webgpu_render_recorder *, float x, float y,
    float width, float height, float min_depth, float max_depth);
bool wpe_webgpu_render_pass_set_scissor(wpe_webgpu_render_recorder *, uint32_t x, uint32_t y, uint32_t width, uint32_t height);
bool wpe_webgpu_render_pass_set_blend_constant(wpe_webgpu_render_recorder *, double r, double g, double b, double a);
bool wpe_webgpu_render_pass_set_stencil_reference(wpe_webgpu_render_recorder *, uint32_t);
bool wpe_webgpu_render_pass_begin_occlusion_query(wpe_webgpu_render_recorder *, uint32_t index);
bool wpe_webgpu_render_pass_end_occlusion_query(wpe_webgpu_render_recorder *);
bool wpe_webgpu_render_pass_execute_bundles(wpe_webgpu_render_recorder *, const wpe_webgpu_render_bundle *const *, size_t count);

/* Each consumes the owning handle once. NULL is a no-op. */
void wpe_webgpu_render_recorder_release(wpe_webgpu_render_recorder *);
void wpe_webgpu_render_bundle_release(wpe_webgpu_render_bundle *);

#ifdef __cplusplus
}
#endif

#endif /* WPE_WEBGPU_PASS_H */
