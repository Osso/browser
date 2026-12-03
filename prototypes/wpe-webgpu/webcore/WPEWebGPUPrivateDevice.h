#pragma once

#include <WebCore/WebGPUDevice.h>
#include <wpe_webgpu_native.h>

namespace WebCore::WebGPU {

struct DeviceDescriptor;

// Private native-backed subset. Not connected to the page adapter or IPC.
RefPtr<Device> createWPEPrivateDevice(wpe_webgpu_adapter*, const DeviceDescriptor&);

} // namespace WebCore::WebGPU
