#pragma once

#include <WebCore/WebGPUExtent3D.h>
#include <optional>
#include <wpe_webgpu_texture.h>

namespace WebCore::WebGPU {

class WPEPrototypeDeviceState;
struct ImageCopyTexture;
struct ImageDataLayout;

// Disengaged only for a sequence of the wrong length.
std::optional<wpe_webgpu_extent> nativeExtent(const Extent3D&);
std::optional<wpe_webgpu_texture_copy> nativeTextureCopy(const WPEPrototypeDeviceState&, const ImageCopyTexture&);
wpe_webgpu_buffer_layout nativeBufferLayout(const ImageDataLayout&);

} // namespace WebCore::WebGPU
