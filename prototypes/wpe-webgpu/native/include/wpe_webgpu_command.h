#ifndef WPE_WEBGPU_COMMAND_H
#define WPE_WEBGPU_COMMAND_H

#include "wpe_webgpu_buffer.h"
#include "wpe_webgpu_texture.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct wpe_webgpu_command_encoder wpe_webgpu_command_encoder;
typedef struct wpe_webgpu_command_buffer wpe_webgpu_command_buffer;

/* Owning encoder, NULL on failure. Retains the native device. All operations
 * on related handles and submissions must be serialized. Never pass a released
 * handle. */
wpe_webgpu_command_encoder *wpe_webgpu_command_encoder_create(const wpe_webgpu_device *);

/* Record real commands. Both resources must be live, unmapped (for buffers),
 * owned by the encoder's device, and have the required usage. Copy offsets and
 * sizes must be 4-byte aligned and in bounds; source and destination buffers
 * must be different. A backend encoding error invalidates the encoder. */
bool wpe_webgpu_command_encoder_copy_buffer_to_buffer(wpe_webgpu_command_encoder *,
    const wpe_webgpu_buffer *source, uint64_t source_offset,
    const wpe_webgpu_buffer *destination, uint64_t destination_offset, uint64_t size);

/* One render pass with one default color view, clear load and store. The
 * texture must have RENDER_ATTACHMENT usage. All channels must be finite. */
bool wpe_webgpu_command_encoder_clear_color(wpe_webgpu_command_encoder *,
    const wpe_webgpu_texture_view *, double r, double g, double b, double a);

/* Record a single-mip 2D copy between distinct, copy-compatible textures. */
bool wpe_webgpu_command_encoder_copy_texture_to_texture(wpe_webgpu_command_encoder *,
    const wpe_webgpu_texture *source, const wpe_webgpu_texture *destination,
    uint32_t sx, uint32_t sy, uint32_t dx, uint32_t dy, uint32_t width, uint32_t height);

/* Copies a nonempty rectangle at mip 0, layer 0 into the destination buffer.
 * offset is texel-aligned. bytes_per_row covers the source width and is a
 * multiple of 256. Zero stride is supported only for a single row. The final
 * row does not require trailing padding. */
bool wpe_webgpu_command_encoder_copy_texture_to_buffer(wpe_webgpu_command_encoder *,
    const wpe_webgpu_texture *source, const wpe_webgpu_buffer *destination,
    uint32_t x, uint32_t y, uint32_t width, uint32_t height,
    uint64_t offset, uint32_t bytes_per_row);

/* Consumes the encoder contents on the first finish attempt (not the handle).
 * Returns an owning command buffer or NULL. */
wpe_webgpu_command_buffer *wpe_webgpu_command_encoder_finish(wpe_webgpu_command_encoder *);

/* One atomic submission. NULL list allowed only for count 0. All entries must
 * be distinct, unconsumed command buffers from the supplied device; invalid
 * lists are rejected without consuming any contents. Once the validated list
 * is passed to wgpu, all contents are consumed, including on backend rejection
 * (e.g. resources destroyed after recording). No partial batch executes on
 * validation failure. Does not wait for GPU completion or release handles. */
bool wpe_webgpu_queue_submit(const wpe_webgpu_device *, wpe_webgpu_command_buffer *const *, size_t count);

/* Release consumes each owning handle exactly once. NULL is a no-op. */
void wpe_webgpu_command_encoder_release(wpe_webgpu_command_encoder *);
void wpe_webgpu_command_buffer_release(wpe_webgpu_command_buffer *);

#ifdef __cplusplus
}
#endif

#endif /* WPE_WEBGPU_COMMAND_H */
