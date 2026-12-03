#ifndef WPE_WEBGPU_UPLOAD_H
#define WPE_WEBGPU_UPLOAD_H

#include "wpe_webgpu_texture.h"
#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Writes a region at mip 0, layer 0 of a live COPY_DST texture owned by the
 * supplied device. Source offset and row pitch are in bytes; pitch 0 means
 * omitted (only valid for at most one row). No 256-byte alignment requirement.
 * Source is copied before returning; NULL data is allowed only with size 0.
 * Returns false on invalid region/layout, unsupported resource or backend error.
 * Serialize operations on related handles and never pass released handles. */
bool wpe_webgpu_queue_write_texture(const wpe_webgpu_device *, const wpe_webgpu_texture *,
    uint32_t x, uint32_t y, uint32_t width, uint32_t height,
    const uint8_t *data, size_t data_size, uint64_t offset, uint32_t bytes_per_row);

#ifdef __cplusplus
}
#endif

#endif /* WPE_WEBGPU_UPLOAD_H */
