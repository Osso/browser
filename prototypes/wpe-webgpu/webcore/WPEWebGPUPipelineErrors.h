#pragma once

#include <WebCore/WebGPUBindGroup.h>
#include <WebCore/WebGPUBindGroupLayout.h>
#include <WebCore/WebGPUComputePipeline.h>
#include <WebCore/WebGPUPipelineLayout.h>
#include <WebCore/WebGPURenderPipeline.h>
#include <WebCore/WebGPUSampler.h>
#include <WebCore/WebGPUShaderModule.h>

namespace WebCore::WebGPU {

class WPEPrototypeDeviceState;

// Typed error results for the concrete Device boundary. Callers report the
// creation error; these objects have no native handles or device registration.
Ref<Sampler> createWPEInvalidSampler();
Ref<BindGroupLayout> createWPEInvalidBindGroupLayout();
Ref<PipelineLayout> createWPEInvalidPipelineLayout();
Ref<BindGroup> createWPEInvalidBindGroup();
Ref<ShaderModule> createWPEInvalidShaderModule(const String& reason);
Ref<RenderPipeline> createWPEInvalidRenderPipeline(WPEPrototypeDeviceState&);
Ref<ComputePipeline> createWPEInvalidComputePipeline(WPEPrototypeDeviceState&);

} // namespace WebCore::WebGPU
