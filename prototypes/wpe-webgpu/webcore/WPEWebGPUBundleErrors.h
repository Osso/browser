#pragma once

#include <WebCore/WebGPUQuerySet.h>
#include <WebCore/WebGPURenderBundleEncoder.h>

namespace WebCore::WebGPU {

class WPEPrototypeDeviceState;

// Typed error objects for remote receivers, without native resources.
Ref<RenderBundleEncoder> createWPEInvalidRenderBundleEncoder(WPEPrototypeDeviceState&);
Ref<QuerySet> createWPEInvalidQuerySet();

} // namespace WebCore::WebGPU
