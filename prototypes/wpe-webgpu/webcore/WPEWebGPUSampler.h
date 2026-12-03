#pragma once

#include <WebCore/WebGPUSampler.h>
#include <wpe_webgpu_sampler.h>

namespace WebCore::WebGPU {

struct SamplerDescriptor;

// Returns null for an unsupported or invalid descriptor or a lost device.
RefPtr<Sampler> createWPEPrototypeSampler(wpe_webgpu_device*, const SamplerDescriptor&);

} // namespace WebCore::WebGPU
