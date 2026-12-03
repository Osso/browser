#ifndef WPE_WEBGPU_NATIVE_H
#define WPE_WEBGPU_NATIVE_H

#include <stdbool.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct wpe_webgpu_adapter wpe_webgpu_adapter;

enum {
    WPE_WEBGPU_POWER_DEFAULT = 0,
    WPE_WEBGPU_POWER_LOW = 1,
    WPE_WEBGPU_POWER_HIGH = 2
};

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

#ifdef __cplusplus
}
#endif

#endif /* WPE_WEBGPU_NATIVE_H */
