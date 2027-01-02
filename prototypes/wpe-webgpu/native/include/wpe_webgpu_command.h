#ifndef WPE_WEBGPU_COMMAND_H
#define WPE_WEBGPU_COMMAND_H

#include "wpe_webgpu_bind_group.h"
#include "wpe_webgpu_buffer.h"
#include "wpe_webgpu_pipeline.h"
#include "wpe_webgpu_texture.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct wpe_webgpu_command_encoder wpe_webgpu_command_encoder;
typedef struct wpe_webgpu_command_buffer wpe_webgpu_command_buffer;
typedef struct wpe_webgpu_query_set wpe_webgpu_query_set;
typedef struct wpe_webgpu_compute_pass wpe_webgpu_compute_pass;

/* All handles are borrowed for the call and serialized by the caller. A false
 * result while recording invalidates the encoder. wgpu reports most errors of
 * pass commands only when the encoder is finished. */
wpe_webgpu_command_encoder *wpe_webgpu_command_encoder_create(const wpe_webgpu_device *);
bool wpe_webgpu_command_encoder_copy_buffer_to_buffer(wpe_webgpu_command_encoder *,
    const wpe_webgpu_buffer *source, uint64_t source_offset,
    const wpe_webgpu_buffer *destination, uint64_t destination_offset, uint64_t size);
bool wpe_webgpu_command_encoder_clear_buffer(wpe_webgpu_command_encoder *, const wpe_webgpu_buffer *,
    uint64_t offset, uint64_t size, bool has_size);
bool wpe_webgpu_command_encoder_copy_texture_to_texture(wpe_webgpu_command_encoder *,
    const wpe_webgpu_texture_copy *source, const wpe_webgpu_texture_copy *destination, const wpe_webgpu_extent *);
bool wpe_webgpu_command_encoder_copy_texture_to_buffer(wpe_webgpu_command_encoder *,
    const wpe_webgpu_texture_copy *source, const wpe_webgpu_buffer *destination,
    const wpe_webgpu_buffer_layout *, const wpe_webgpu_extent *);
bool wpe_webgpu_command_encoder_copy_buffer_to_texture(wpe_webgpu_command_encoder *,
    const wpe_webgpu_buffer *source, const wpe_webgpu_buffer_layout *,
    const wpe_webgpu_texture_copy *destination, const wpe_webgpu_extent *);
bool wpe_webgpu_command_encoder_resolve_query_set(wpe_webgpu_command_encoder *, const wpe_webgpu_query_set *,
    uint32_t first, uint32_t count, const wpe_webgpu_buffer *destination, uint64_t offset);

/* Ends the encoder. NULL when any recorded command was invalid. */
wpe_webgpu_command_buffer *wpe_webgpu_command_encoder_finish(wpe_webgpu_command_encoder *);

/* Consumes the commands of all buffers, not their handles. An invalid list
 * entry rejects the whole list before any command is scheduled. */
bool wpe_webgpu_queue_submit(const wpe_webgpu_device *, wpe_webgpu_command_buffer *const *buffers, size_t count);

wpe_webgpu_compute_pass *wpe_webgpu_compute_pass_begin(wpe_webgpu_command_encoder *);
bool wpe_webgpu_compute_pass_set_pipeline(wpe_webgpu_compute_pass *, const wpe_webgpu_compute_pipeline *);
/* A NULL group clears the slot. */
bool wpe_webgpu_compute_pass_set_bind_group(wpe_webgpu_compute_pass *, uint32_t index,
    const wpe_webgpu_bind_group *, const uint32_t *offsets, size_t count);
bool wpe_webgpu_compute_pass_dispatch(wpe_webgpu_compute_pass *, uint32_t x, uint32_t y, uint32_t z);
bool wpe_webgpu_compute_pass_dispatch_indirect(wpe_webgpu_compute_pass *, const wpe_webgpu_buffer *, uint64_t offset);
bool wpe_webgpu_compute_pass_end(wpe_webgpu_compute_pass *);

wpe_webgpu_query_set *wpe_webgpu_occlusion_query_set_create(const wpe_webgpu_device *, uint32_t count);
void wpe_webgpu_query_set_destroy(const wpe_webgpu_query_set *);

/* Each consumes the owning handle once. NULL is a no-op. */
void wpe_webgpu_command_encoder_release(wpe_webgpu_command_encoder *);
void wpe_webgpu_command_buffer_release(wpe_webgpu_command_buffer *);
void wpe_webgpu_compute_pass_release(wpe_webgpu_compute_pass *);
void wpe_webgpu_query_set_release(wpe_webgpu_query_set *);

#ifdef __cplusplus
}
#endif

#endif /* WPE_WEBGPU_COMMAND_H */
