#pragma once

#include <WebCore/WebGPUDevice.h>
#include <wpe_webgpu_native.h>

namespace WebCore::WebGPU {

struct DeviceDescriptor;
class WPEPrototypeDeviceState;

// Standalone device used for offscreen verification without a render node.
RefPtr<Device> createWPEPrivateDevice(wpe_webgpu_adapter*, const DeviceDescriptor&);
RefPtr<Device> createWPEPrivatePresentDevice(wpe_webgpu_adapter*, int renderNodeFD);
RefPtr<Device> createWPEPageDevice(wpe_webgpu_adapter*, const DeviceDescriptor&);
WPEPrototypeDeviceState* wpePresentDeviceState(Device&);

} // namespace WebCore::WebGPU
