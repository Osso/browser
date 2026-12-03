#ifndef WPE_WEBGPU_PASS_H
#define WPE_WEBGPU_PASS_H

#include "wpe_webgpu_pipeline.h"
#include "wpe_webgpu_bind_group.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct wpe_webgpu_render_pass wpe_webgpu_render_pass;

/* Records one color attachment, with Load or Clear and Store. No GPU commands
 * are encoded until end. Imported targets must already be initialized for Load.
 * Resource handles and offset arrays are borrowed only during the call. The
 * recorder retains native resources independently. Related calls must be serialized.
 * A failed operation permanently invalidates the recorder. */
wpe_webgpu_render_pass *wpe_webgpu_pass_create(wpe_webgpu_command_encoder *,
    const wpe_webgpu_texture_view *, bool load, double r, double g, double b, double a);
bool wpe_webgpu_pass_set_pipeline(wpe_webgpu_render_pass *, const wpe_webgpu_render_pipeline *);
/* NULL group unsets the binding and requires zero dynamic offsets. */
bool wpe_webgpu_pass_set_bind_group(wpe_webgpu_render_pass *, uint32_t index,
    const wpe_webgpu_bind_group *, const uint32_t *offsets, size_t count);
/* NULL vertex buffer unsets the slot; use zero offset and omit size. Omitted
 * size binds the remaining bytes. Empty buffer ranges are not supported. */
bool wpe_webgpu_pass_set_vertex_buffer(wpe_webgpu_render_pass *, uint32_t slot,
    const wpe_webgpu_buffer *, uint64_t offset, uint64_t size, bool has_size);
/* index_bytes is 2 (uint16) or 4 (uint32). */
bool wpe_webgpu_pass_set_index_buffer(wpe_webgpu_render_pass *, const wpe_webgpu_buffer *,
    uint32_t index_bytes, uint64_t offset, uint64_t size, bool has_size);
bool wpe_webgpu_pass_set_viewport(wpe_webgpu_render_pass *, float x, float y, float w, float h,
    float min_depth, float max_depth);
bool wpe_webgpu_pass_set_scissor(wpe_webgpu_render_pass *, uint32_t x, uint32_t y,
    uint32_t w, uint32_t h);
bool wpe_webgpu_pass_draw(wpe_webgpu_render_pass *, uint32_t vertices, uint32_t instances,
    uint32_t first_vertex, uint32_t first_instance);
bool wpe_webgpu_pass_draw_indexed(wpe_webgpu_render_pass *, uint32_t indices, uint32_t instances,
    uint32_t first_index, int32_t base_vertex, uint32_t first_instance);
/* End consumes the recording even on failure, but does not release the handle.
 * Must supply the original encoder. Backend validation can be deferred until
 * encoder finish or queue submission. A backend rejection prevents submission. */
bool wpe_webgpu_pass_end(wpe_webgpu_render_pass *, wpe_webgpu_command_encoder *);
/* NULL is a no-op. Abandoning a recorder does not encode a pass. */
void wpe_webgpu_pass_release(wpe_webgpu_render_pass *);

#ifdef __cplusplus
}
#endif
#endif
