#pragma once

#include <WebCore/WebGPU.h>

namespace WebCore::WebGPU {

// GPU-process entry point for the private WPE engine build.
RefPtr<GPU> createWPEPrototypeGPU();

} // namespace WebCore::WebGPU
