#pragma once

#include <WebCore/WebGPUShaderModule.h>
#include <wpe_webgpu_native.h>

namespace WebCore::WebGPU {

struct ShaderModuleDescriptor;

// Only WGSL without compilation hints. Invalid or unsupported descriptors
// return null; compilation info is available only for accepted modules.
RefPtr<ShaderModule> createWPEPrototypeShaderModule(wpe_webgpu_device*, const ShaderModuleDescriptor&);

} // namespace WebCore::WebGPU
