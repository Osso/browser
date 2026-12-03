#ifndef WPE_WEBGPU_BUFFER_H
#define WPE_WEBGPU_BUFFER_H

#include "wpe_webgpu_native.h"
#include <stddef.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct wpe_webgpu_buffer wpe_webgpu_buffer;

enum {
    WPE_WEBGPU_MAP_READ = 1,
    WPE_WEBGPU_MAP_WRITE = 2
};

/* Usage is the WebGPU GPUBufferUsage bitmask. NULL on failure. The buffer
 * retains native device/queue references; the device handle can be released
 * after creation. All operations on a buffer must be serialized. */
wpe_webgpu_buffer *wpe_webgpu_buffer_create(const wpe_webgpu_device *, uint64_t size, uint32_t usage, bool mapped_at_creation);

/* Writes to the queue of the supplied live device (must own the buffer).
 * The data span must contain size initialized bytes (NULL allowed for size 0).
 * The source is borrowed only for the duration of the call. */
bool wpe_webgpu_buffer_write(const wpe_webgpu_device *, wpe_webgpu_buffer *, uint64_t offset, const uint8_t *data, size_t size);

/* Synchronously waits for a native map, with a bounded device poll. Returns
 * false on failure. No mapped memory pointers cross the ABI. */
bool wpe_webgpu_buffer_map(wpe_webgpu_buffer *, uint32_t mode, uint64_t offset, uint64_t size);

/* Copies between caller-owned initialized memory and the native mapped range.
 * The range must be within the successful map and have the correct map mode.
 * A NULL data pointer is accepted only for size 0. */
bool wpe_webgpu_buffer_read_mapped(wpe_webgpu_buffer *, uint64_t offset, uint8_t *data, size_t size);
bool wpe_webgpu_buffer_write_mapped(wpe_webgpu_buffer *, uint64_t offset, const uint8_t *data, size_t size);

/* Ends the map. Destroy invalidates the resource but not the owning handle;
 * unmap and destroy are idempotent. Release consumes the handle exactly once.
 * A NULL handle is a no-op. No use is allowed after release. */
void wpe_webgpu_buffer_unmap(wpe_webgpu_buffer *);
void wpe_webgpu_buffer_destroy(wpe_webgpu_buffer *);
void wpe_webgpu_buffer_release(wpe_webgpu_buffer *);

#ifdef __cplusplus
}
#endif

#endif /* WPE_WEBGPU_BUFFER_H */
