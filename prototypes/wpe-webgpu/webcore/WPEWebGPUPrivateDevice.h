#pragma once

#include <WebCore/WebGPUDevice.h>
#include <wpe_webgpu_native.h>

namespace WebCore::WebGPU {

struct DeviceDescriptor;
class WPEPrototypeDeviceState;

// Private native-backed subset. Not connected to the page adapter or IPC.
RefPtr<Device> createWPEPrivateDevice(wpe_webgpu_adapter*, const DeviceDescriptor&);
RefPtr<Device> createWPEPrivatePresentDevice(wpe_webgpu_adapter*, int renderNodeFD);
WPEPrototypeDeviceState* wpePresentDeviceState(Device&);

} // namespace WebCore::WebGPU
