#pragma once

#include <WebCore/WebGPU.h>

namespace WebCore::WebGPU {

// Adapter discovery only. Device creation and rendering are not implemented.
RefPtr<GPU> createWPEPrototypeGPU();

} // namespace WebCore::WebGPU
