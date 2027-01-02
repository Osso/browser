#ifndef WPE_WEBGPU_BIND_GROUP_H
#define WPE_WEBGPU_BIND_GROUP_H

#include "wpe_webgpu_pipeline.h"
#include "wpe_webgpu_buffer.h"
#include "wpe_webgpu_sampler.h"
#include "wpe_webgpu_texture.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct wpe_webgpu_bind_group wpe_webgpu_bind_group;

typedef struct wpe_webgpu_bind_group_entry {
    uint32_t binding;
    const wpe_webgpu_buffer* buffer;
    uint64_t offset;
    uint64_t size;
    bool has_size;
    const wpe_webgpu_texture_view* texture_view;
    const wpe_webgpu_sampler* sampler;
} wpe_webgpu_bind_group_entry;

/* One resource per entry. For buffers, has_size=false binds the remainder of
 * the buffer starting at offset. Zero count permits NULL entries. All inputs are
 * borrowed for this call. The returned group retains its native resources;
 * destroying or mapping a backing resource can still invalidate use.
 * NULL on failure. Serialize operations on related handles. */
wpe_webgpu_bind_group *wpe_webgpu_bind_group_create(const wpe_webgpu_device *device,
    const wpe_webgpu_bind_group_layout *layout, const wpe_webgpu_bind_group_entry *entries,
    size_t count);

/* Consumes the owning handle once. NULL is a no-op. */
void wpe_webgpu_bind_group_release(wpe_webgpu_bind_group *);

#ifdef __cplusplus
}
#endif
#endif
