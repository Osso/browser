#ifndef WPE_WEBGPU_PIPELINE_H
#define WPE_WEBGPU_PIPELINE_H

#include "wpe_webgpu_command.h"
#include "wpe_webgpu_shader.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct wpe_webgpu_render_pipeline wpe_webgpu_render_pipeline;
typedef struct wpe_webgpu_bind_group_layout wpe_webgpu_bind_group_layout;
typedef struct wpe_webgpu_pipeline_layout wpe_webgpu_pipeline_layout;

/* The prototype accepts triangle lists with no vertex buffers,
 * one RGBA8/BGRA8 color target, no blending, depth or multisampling.
 * A NULL layout requests native automatic layout; a non-NULL layout is explicit.
 * An entry point is a nonempty UTF-8 byte span or NULL/0 for automatic selection.
 * Shader and layout handles may be released after successful creation. */
wpe_webgpu_render_pipeline *wpe_webgpu_render_pipeline_create(const wpe_webgpu_device *,
    const wpe_webgpu_shader_module *vertex, const uint8_t *vertex_entry, size_t vertex_len,
    const wpe_webgpu_shader_module *fragment, const uint8_t *fragment_entry, size_t fragment_len,
    uint32_t format, const wpe_webgpu_pipeline_layout *layout);

/* Create an explicit pipeline layout from ordered bind group layouts.
 * Zero count permits NULL groups and creates an empty explicit layout.
 * Invalid counts, NULL elements, foreign or lost devices return NULL. */
wpe_webgpu_pipeline_layout *wpe_webgpu_pipeline_layout_create(const wpe_webgpu_device *,
    const wpe_webgpu_bind_group_layout * const *groups, size_t count);
void wpe_webgpu_pipeline_layout_release(wpe_webgpu_pipeline_layout *);

/* Each returned layout is an independently owned native handle. Creation or
 * lookup returns NULL on failure, including a lost or foreign device or an
 * invalid index. Pipeline-derived layouts retain their native resource after
 * pipeline release. Release each non-NULL result once. */
wpe_webgpu_bind_group_layout *wpe_webgpu_empty_bind_group_layout_create(const wpe_webgpu_device *);
wpe_webgpu_bind_group_layout *wpe_webgpu_render_pipeline_get_bind_group_layout(const wpe_webgpu_device *,
    const wpe_webgpu_render_pipeline *, uint32_t index);
/* False for NULL, a foreign device, or loss reported by the backend. */
bool wpe_webgpu_bind_group_layout_is_valid(const wpe_webgpu_device *, const wpe_webgpu_bind_group_layout *);
void wpe_webgpu_bind_group_layout_release(wpe_webgpu_bind_group_layout *);

/* Record one draw in one color pass, clearing to the supplied RGBA color first.
 * A finished encoder, incompatible device or attachment is rejected. This is
 * an internal fixed-state operation, not WebCore's general render pass API. */
bool wpe_webgpu_command_encoder_draw(wpe_webgpu_command_encoder *, const wpe_webgpu_render_pipeline *,
    const wpe_webgpu_texture_view *, uint32_t first_vertex, uint32_t vertex_count,
    double clear_r, double clear_g, double clear_b, double clear_a);
void wpe_webgpu_render_pipeline_release(wpe_webgpu_render_pipeline *);

#ifdef __cplusplus
}
#endif
#endif
