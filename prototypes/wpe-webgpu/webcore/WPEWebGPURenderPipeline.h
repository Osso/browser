#pragma once

#include <WebCore/WebGPURenderPipeline.h>

namespace WebCore::WebGPU {

class WPEPrototypeDeviceState;
struct RenderPipelineDescriptor;

// Fixed-state render pipeline for the private device test. Supports automatic
// and registered explicit pipeline layouts, and native bind group layout queries.
RefPtr<RenderPipeline> createWPEPrototypeRenderPipeline(WPEPrototypeDeviceState&, const RenderPipelineDescriptor&);

} // namespace WebCore::WebGPU
