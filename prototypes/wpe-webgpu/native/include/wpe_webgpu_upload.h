#ifndef WPE_WEBGPU_UPLOAD_H
#define WPE_WEBGPU_UPLOAD_H

#include "wpe_webgpu_texture.h"

#ifdef __cplusplus
extern "C" {
#endif

/* Writes a region of a live COPY_DST texture owned by the supplied device. The
 * source has no row alignment requirement and is copied before the call returns. */
bool wpe_webgpu_queue_write_texture(const wpe_webgpu_device *, const wpe_webgpu_texture_copy *,
    const uint8_t *data, size_t data_size, const wpe_webgpu_buffer_layout *, const wpe_webgpu_extent *);

#ifdef __cplusplus
}
#endif

#endif /* WPE_WEBGPU_UPLOAD_H */
