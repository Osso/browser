#pragma once

#include <WebCore/WebGPUQueue.h>

namespace WebCore::WebGPU {

class WPEPrototypeDeviceState;

// Queue holds the native-backed device state alive, independently of other owners.
Ref<Queue> createWPEPrototypeQueue(WPEPrototypeDeviceState&);

} // namespace WebCore::WebGPU
