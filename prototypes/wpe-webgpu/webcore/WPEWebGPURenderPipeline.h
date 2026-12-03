#pragma once

#include <WebCore/WebGPURenderPipeline.h>

namespace WebCore::WebGPU {

class WPEPrototypeDeviceState;
struct RenderPipelineDescriptor;

// Fixed-state render pipeline for the private device test. Bind group layout
// queries are not supported by this prototype.
RefPtr<RenderPipeline> createWPEPrototypeRenderPipeline(WPEPrototypeDeviceState&, const RenderPipelineDescriptor&);

} // namespace WebCore::WebGPU
