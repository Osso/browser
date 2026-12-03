#pragma once

#include <WebCore/WebGPUExtent3D.h>
#include <WebCore/WebGPUTexture.h>
#include <wpe_webgpu_native.h>

namespace WebCore::WebGPU {

class WPEPrototypeDeviceState;
struct ImageCopyTexture;
struct TextureDescriptor;

struct WPEPrototypeTextureRegion {
    uint32_t x;
    uint32_t y;
    uint32_t width;
    uint32_t height;
};
std::optional<WPEPrototypeTextureRegion> resolveWPEPrototypeTextureRegion(const ImageCopyTexture&, const Extent3D&);

// Only single-layer, single-mip, single-sample 2D RGBA8/BGRA8 textures and
// default-equivalent views. Unsupported or invalid texture descriptors return
// null. View creation errors return typed invalid views when owner is non-null.
bool supportsWPEPrototypeTextureDescriptor(wpe_webgpu_device*, const TextureDescriptor&);
RefPtr<Texture> createWPEPrototypeTexture(wpe_webgpu_device*, const TextureDescriptor&, WPEPrototypeDeviceState* owner = nullptr);

} // namespace WebCore::WebGPU
