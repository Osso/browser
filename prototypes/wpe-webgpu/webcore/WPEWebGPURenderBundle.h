#pragma once

#include <WebCore/WebGPURenderBundleEncoder.h>

namespace WebCore::WebGPU {

class WPEPrototypeDeviceState;
struct RenderBundleEncoderDescriptor;

// Reports a failure, and then returns an encoder that gives an invalid bundle.
Ref<RenderBundleEncoder> createWPEWebGPURenderBundleEncoder(WPEPrototypeDeviceState&, const RenderBundleEncoderDescriptor&);

} // namespace WebCore::WebGPU
