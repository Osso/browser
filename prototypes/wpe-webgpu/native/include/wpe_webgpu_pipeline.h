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
 * one RGBA8/BGRA8 (linear or sRGB) or RGBA16_FLOAT color target,
 * no blending, depth or multisampling.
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

enum {
    WPE_WEBGPU_SHADER_STAGE_VERTEX = 1,
    WPE_WEBGPU_SHADER_STAGE_FRAGMENT = 2,
    WPE_WEBGPU_SHADER_STAGE_COMPUTE = 4,
};

enum {
    WPE_WEBGPU_BINDING_UNIFORM_BUFFER = 1,
    WPE_WEBGPU_BINDING_READ_ONLY_STORAGE_BUFFER = 2,
    WPE_WEBGPU_BINDING_FILTERING_SAMPLER = 3,
    WPE_WEBGPU_BINDING_FLOAT_TEXTURE_2D = 4,
    WPE_WEBGPU_BINDING_UNFILTERABLE_FLOAT_TEXTURE_2D = 5,
};

typedef struct {
    uint32_t binding;
    uint32_t visibility; /* bitwise combination of WPE_WEBGPU_SHADER_STAGE_* */
    uint32_t kind; /* one WPE_WEBGPU_BINDING_* value */
    uint32_t has_dynamic_offset; /* 0 or 1; buffers only */
    uint64_t min_binding_size; /* buffers only; zero defers size validation */
} wpe_webgpu_bind_group_layout_entry;

/* Create a real explicit layout. Textures are single-sample 2D views. Both
 * buffer-only fields must be zero for other binding kinds. Zero count permits
 * NULL entries. On failure, optional descriptor_rejected is true only for a
 * rejected descriptor, not loss, allocation or other native failures. */
wpe_webgpu_bind_group_layout *wpe_webgpu_bind_group_layout_create(const wpe_webgpu_device *,
    const wpe_webgpu_bind_group_layout_entry *entries, size_t count, bool *descriptor_rejected);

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
 * The pipeline format must match the view format (not necessarily its texture's
 * original format). A finished encoder, incompatible device or attachment is rejected. This is
 * an internal fixed-state operation, not WebCore's general render pass API. */
bool wpe_webgpu_command_encoder_draw(wpe_webgpu_command_encoder *, const wpe_webgpu_render_pipeline *,
    const wpe_webgpu_texture_view *, uint32_t first_vertex, uint32_t vertex_count,
    double clear_r, double clear_g, double clear_b, double clear_a);
void wpe_webgpu_render_pipeline_release(wpe_webgpu_render_pipeline *);

#ifdef __cplusplus
}
#endif
#endif
