#pragma once

#include <WebCore/WebGPUCommandEncoder.h>

namespace WebCore::WebGPU {

class WPEPrototypeDeviceState;

RefPtr<CommandEncoder> createWPEPrototypeCommandEncoder(WPEPrototypeDeviceState&);

} // namespace WebCore::WebGPU
