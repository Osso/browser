#ifndef WPE_WEBGPU_NATIVE_H
#define WPE_WEBGPU_NATIVE_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct wpe_webgpu_adapter wpe_webgpu_adapter;
typedef struct wpe_webgpu_device wpe_webgpu_device;

enum {
    WPE_WEBGPU_POWER_DEFAULT = 0,
    WPE_WEBGPU_POWER_LOW = 1,
    WPE_WEBGPU_POWER_HIGH = 2
};

/* Every enum field of a descriptor is the ordinal of the WebCore::WebGPU enum
 * value. WPE_WEBGPU_ABSENT stands for an omitted optional enum or count. */
#define WPE_WEBGPU_ABSENT UINT32_MAX

enum {
    WPE_WEBGPU_ERROR_VALIDATION = 1,
    WPE_WEBGPU_ERROR_OUT_OF_MEMORY = 2,
    WPE_WEBGPU_ERROR_INTERNAL = 3
};

/* The reason why the last native call on this thread failed, as NUL-terminated
 * UTF-8, valid until the next native call. NULL means that the call succeeded or
 * that the device is lost. A non-NULL kind receives a WPE_WEBGPU_ERROR_* value. */
const char *wpe_webgpu_last_error(uint32_t *kind);

typedef struct wpe_webgpu_limits {
    uint32_t maxTextureDimension1D;
    uint32_t maxTextureDimension2D;
    uint32_t maxTextureDimension3D;
    uint32_t maxTextureArrayLayers;
    uint32_t maxBindGroups;
    uint32_t maxBindGroupsPlusVertexBuffers;
    uint32_t maxBindingsPerBindGroup;
    uint32_t maxDynamicUniformBuffersPerPipelineLayout;
    uint32_t maxDynamicStorageBuffersPerPipelineLayout;
    uint32_t maxSampledTexturesPerShaderStage;
    uint32_t maxSamplersPerShaderStage;
    uint32_t maxStorageBuffersPerShaderStage;
    uint32_t maxStorageTexturesPerShaderStage;
    uint32_t maxUniformBuffersPerShaderStage;
    uint64_t maxUniformBufferBindingSize;
    uint64_t maxStorageBufferBindingSize;
    uint32_t minUniformBufferOffsetAlignment;
    uint32_t minStorageBufferOffsetAlignment;
    uint32_t maxVertexBuffers;
    uint64_t maxBufferSize;
    uint32_t maxVertexAttributes;
    uint32_t maxVertexBufferArrayStride;
    uint32_t maxInterStageShaderVariables;
    uint32_t maxColorAttachments;
    uint32_t maxColorAttachmentBytesPerSample;
    uint32_t maxComputeWorkgroupStorageSize;
    uint32_t maxComputeInvocationsPerWorkgroup;
    uint32_t maxComputeWorkgroupSizeX;
    uint32_t maxComputeWorkgroupSizeY;
    uint32_t maxComputeWorkgroupSizeZ;
    uint32_t maxComputeWorkgroupsPerDimension;
    uint32_t maxStorageBuffersInFragmentStage;
    uint32_t maxStorageTexturesInFragmentStage;
    uint32_t maxStorageBuffersInVertexStage;
    uint32_t maxStorageTexturesInVertexStage;
} wpe_webgpu_limits;

/* Owns a physical Vulkan adapter and its instance. NULL on failure or if
 * force_fallback_adapter is true. Power preference is a soft preference. */
wpe_webgpu_adapter *wpe_webgpu_adapter_create(uint32_t power_preference, bool force_fallback_adapter);

/* Borrowed, NUL-terminated UTF-8 name valid until destroy. NULL for NULL. */
const char *wpe_webgpu_adapter_name(const wpe_webgpu_adapter *adapter);

/* Borrowed adapter limits valid until destroy. NULL for NULL. */
const wpe_webgpu_limits *wpe_webgpu_adapter_limits(const wpe_webgpu_adapter *adapter);

/* Releases the handle and invalidates its name and limits. NULL is a no-op.
 * All non-NULL handles must come from create. Do not use a destroyed handle
 * or its name, destroy twice, or use either concurrently with destruction. */
void wpe_webgpu_adapter_destroy(wpe_webgpu_adapter *adapter);

/* Checks a core WebGPU limit against the default device limits, not adapter
 * capabilities. Names are exact case-sensitive bytes, without a terminator.
 * Maxima must not exceed the default; alignment minima must not be smaller.
 * Unknown names, NULL and invalid lengths return false. For valid lengths,
 * non-NULL name must point to length readable bytes. */
bool wpe_webgpu_default_limit_supports(const uint8_t *name, size_t length, uint64_t required);

/* Creates an owning device and queue on adapter with default WebGPU limits
 * and no optional features. NULL on failure or for NULL adapter. The adapter
 * must remain live during creation but can be destroyed after this call. */
wpe_webgpu_device *wpe_webgpu_device_create(const wpe_webgpu_adapter *adapter);

/* Borrowed granted device limits, valid until the handle is released with
 * wpe_webgpu_device_destroy, even after mark_destroyed. NULL for NULL. */
const wpe_webgpu_limits *wpe_webgpu_device_limits(const wpe_webgpu_device *device);

/* Submits a queue marker and waits up to timeout_ms for its completion.
 * Returns false on NULL, polling failure or timeout. */
bool wpe_webgpu_device_wait_idle(wpe_webgpu_device *device, uint32_t timeout_ms);

/* Invalidates resources when the page explicitly destroys its device.
 * The handle remains owned by the caller. NULL is a no-op. */
void wpe_webgpu_device_mark_destroyed(wpe_webgpu_device *device);

/* Releases the device and queue. NULL is a no-op. All non-NULL handles must
 * come from create. Do not destroy twice or use concurrently with destroy. */
void wpe_webgpu_device_destroy(wpe_webgpu_device *device);

#ifdef __cplusplus
}
#endif

#endif /* WPE_WEBGPU_NATIVE_H */
