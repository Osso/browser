#ifndef WPE_WEBGPU_PIPELINE_H
#define WPE_WEBGPU_PIPELINE_H

#include "wpe_webgpu_native.h"
#include "wpe_webgpu_shader.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct wpe_webgpu_render_pipeline wpe_webgpu_render_pipeline;
typedef struct wpe_webgpu_compute_pipeline wpe_webgpu_compute_pipeline;
typedef struct wpe_webgpu_bind_group_layout wpe_webgpu_bind_group_layout;
typedef struct wpe_webgpu_pipeline_layout wpe_webgpu_pipeline_layout;

/* UTF-8. NULL data means that the text is absent. */
typedef struct wpe_webgpu_text {
    const uint8_t *data;
    size_t length;
} wpe_webgpu_text;

typedef struct wpe_webgpu_constant {
    wpe_webgpu_text name;
    double value;
} wpe_webgpu_constant;

/* Without an entry point, the module must have exactly one for the stage. */
typedef struct wpe_webgpu_stage {
    const wpe_webgpu_shader_module *module;
    wpe_webgpu_text entry_point;
    const wpe_webgpu_constant *constants;
    size_t constant_count;
} wpe_webgpu_stage;

typedef struct wpe_webgpu_vertex_attribute {
    uint32_t format;
    uint64_t offset;
    uint32_t shader_location;
} wpe_webgpu_vertex_attribute;

/* An absent step mode is an empty slot. */
typedef struct wpe_webgpu_vertex_buffer {
    uint64_t array_stride;
    uint32_t step_mode;
    const wpe_webgpu_vertex_attribute *attributes;
    size_t attribute_count;
} wpe_webgpu_vertex_buffer;

typedef struct wpe_webgpu_blend_component {
    uint32_t source;
    uint32_t destination;
    uint32_t operation;
} wpe_webgpu_blend_component;

/* An absent format is an empty slot. */
typedef struct wpe_webgpu_color_target {
    uint32_t format;
    bool has_blend;
    wpe_webgpu_blend_component color;
    wpe_webgpu_blend_component alpha;
    uint32_t write_mask;
} wpe_webgpu_color_target;

typedef struct wpe_webgpu_stencil_face {
    uint32_t compare;
    uint32_t fail_op;
    uint32_t depth_fail_op;
    uint32_t pass_op;
} wpe_webgpu_stencil_face;

/* depth_write_enabled is 0, 1 or absent. depth_compare can be absent. */
typedef struct wpe_webgpu_depth_stencil {
    uint32_t format;
    uint32_t depth_write_enabled;
    uint32_t depth_compare;
    wpe_webgpu_stencil_face front;
    wpe_webgpu_stencil_face back;
    uint32_t read_mask;
    uint32_t write_mask;
    int32_t bias;
    float bias_slope_scale;
    float bias_clamp;
} wpe_webgpu_depth_stencil;

/* A NULL layout is derived from the shaders. fragment and depth_stencil can be
 * NULL, and strip_index_format can be absent. */
typedef struct wpe_webgpu_render_pipeline_descriptor {
    const wpe_webgpu_pipeline_layout *layout;
    wpe_webgpu_stage vertex;
    const wpe_webgpu_vertex_buffer *buffers;
    size_t buffer_count;
    const wpe_webgpu_stage *fragment;
    const wpe_webgpu_color_target *targets;
    size_t target_count;
    uint32_t topology;
    uint32_t strip_index_format;
    uint32_t front_face;
    uint32_t cull_mode;
    bool unclipped_depth;
    const wpe_webgpu_depth_stencil *depth_stencil;
    uint32_t sample_count;
    uint32_t sample_mask;
    bool alpha_to_coverage;
} wpe_webgpu_render_pipeline_descriptor;

enum {
    WPE_WEBGPU_BINDING_BUFFER = 0,
    WPE_WEBGPU_BINDING_SAMPLER = 1,
    WPE_WEBGPU_BINDING_TEXTURE = 2,
    WPE_WEBGPU_BINDING_STORAGE_TEXTURE = 3
};

/* kind is a WPE_WEBGPU_BINDING_* value. It selects the meaning of kind_type:
 * the buffer type, sampler type, texture sample type or storage access. */
typedef struct wpe_webgpu_bind_group_layout_entry {
    uint32_t binding;
    uint32_t visibility;
    uint32_t kind;
    uint32_t kind_type;
    uint32_t format;
    uint32_t view_dimension;
    bool multisampled;
    bool has_dynamic_offset;
    uint64_t min_binding_size;
} wpe_webgpu_bind_group_layout_entry;

/* Creators return an owning handle, or NULL on failure. Descriptors, spans and
 * handles are borrowed for the call. Zero counts permit NULL spans. */
wpe_webgpu_render_pipeline *wpe_webgpu_render_pipeline_create(const wpe_webgpu_device *, const wpe_webgpu_render_pipeline_descriptor *);
wpe_webgpu_compute_pipeline *wpe_webgpu_compute_pipeline_create(const wpe_webgpu_device *, const wpe_webgpu_pipeline_layout *, const wpe_webgpu_stage *);
wpe_webgpu_pipeline_layout *wpe_webgpu_pipeline_layout_create(const wpe_webgpu_device *, const wpe_webgpu_bind_group_layout *const *groups, size_t count);
wpe_webgpu_bind_group_layout *wpe_webgpu_bind_group_layout_create(const wpe_webgpu_device *, const wpe_webgpu_bind_group_layout_entry *, size_t count);
wpe_webgpu_bind_group_layout *wpe_webgpu_render_pipeline_get_bind_group_layout(const wpe_webgpu_device *, const wpe_webgpu_render_pipeline *, uint32_t index);
wpe_webgpu_bind_group_layout *wpe_webgpu_compute_pipeline_get_bind_group_layout(const wpe_webgpu_device *, const wpe_webgpu_compute_pipeline *, uint32_t index);

/* True only for non-NULL handles of the same live device. */
bool wpe_webgpu_bind_group_layout_is_valid(const wpe_webgpu_device *, const wpe_webgpu_bind_group_layout *);

/* Each consumes the owning handle once. NULL is a no-op. */
void wpe_webgpu_render_pipeline_release(wpe_webgpu_render_pipeline *);
void wpe_webgpu_compute_pipeline_release(wpe_webgpu_compute_pipeline *);
void wpe_webgpu_pipeline_layout_release(wpe_webgpu_pipeline_layout *);
void wpe_webgpu_bind_group_layout_release(wpe_webgpu_bind_group_layout *);

#ifdef __cplusplus
}
#endif

#endif /* WPE_WEBGPU_PIPELINE_H */
