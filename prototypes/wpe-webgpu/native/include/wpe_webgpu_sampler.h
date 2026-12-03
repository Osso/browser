#ifndef WPE_WEBGPU_SAMPLER_H
#define WPE_WEBGPU_SAMPLER_H

#include "wpe_webgpu_native.h"

#ifdef __cplusplus
extern "C" {
#endif

typedef struct wpe_webgpu_sampler wpe_webgpu_sampler;

enum {
    WPE_WEBGPU_SAMPLER_ADDRESS_CLAMP_TO_EDGE = 1,
    WPE_WEBGPU_SAMPLER_ADDRESS_REPEAT = 2,
    WPE_WEBGPU_SAMPLER_ADDRESS_MIRROR_REPEAT = 3
};

enum {
    WPE_WEBGPU_SAMPLER_FILTER_NEAREST = 1,
    WPE_WEBGPU_SAMPLER_FILTER_LINEAR = 2
};

enum {
    WPE_WEBGPU_SAMPLER_COMPARE_NONE = 0,
    WPE_WEBGPU_SAMPLER_COMPARE_NEVER = 1,
    WPE_WEBGPU_SAMPLER_COMPARE_LESS = 2,
    WPE_WEBGPU_SAMPLER_COMPARE_EQUAL = 3,
    WPE_WEBGPU_SAMPLER_COMPARE_LESS_EQUAL = 4,
    WPE_WEBGPU_SAMPLER_COMPARE_GREATER = 5,
    WPE_WEBGPU_SAMPLER_COMPARE_NOT_EQUAL = 6,
    WPE_WEBGPU_SAMPLER_COMPARE_GREATER_EQUAL = 7,
    WPE_WEBGPU_SAMPLER_COMPARE_ALWAYS = 8
};

typedef struct wpe_webgpu_sampler_descriptor {
    uint32_t address_mode_u;
    uint32_t address_mode_v;
    uint32_t address_mode_w;
    uint32_t mag_filter;
    uint32_t min_filter;
    uint32_t mipmap_filter;
    float lod_min_clamp;
    float lod_max_clamp;
    uint32_t compare;
    uint16_t max_anisotropy;
} wpe_webgpu_sampler_descriptor;

/* Creates an owning sampler on the specified device. Device and descriptor
 * are borrowed for this call. NULL on invalid input, native validation failure
 * or device loss. Anisotropy follows wgpu's implementation-dependent clamp. */
wpe_webgpu_sampler *wpe_webgpu_sampler_create(const wpe_webgpu_device *, const wpe_webgpu_sampler_descriptor *);

/* Checks that the sampler belongs to the same live device. NULL is false.
 * Both handles must be valid for this call. */
bool wpe_webgpu_sampler_is_for_device(const wpe_webgpu_sampler *, const wpe_webgpu_device *);

/* Consumes the owning handle exactly once, even after device loss or release.
 * NULL is a no-op. Serialize related operations; never use released handles. */
void wpe_webgpu_sampler_release(wpe_webgpu_sampler *);

#ifdef __cplusplus
}
#endif

#endif /* WPE_WEBGPU_SAMPLER_H */
