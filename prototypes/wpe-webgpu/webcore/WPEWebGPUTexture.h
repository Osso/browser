#pragma once

#include <WebCore/WebGPUTexture.h>
#include <wpe_webgpu_native.h>

namespace WebCore::WebGPU {

struct TextureDescriptor;

// Only single-layer, single-mip, single-sample 2D RGBA8/BGRA8 textures and
// default-equivalent views. Unsupported or invalid descriptors return null.
bool supportsWPEPrototypeTextureDescriptor(wpe_webgpu_device*, const TextureDescriptor&);
RefPtr<Texture> createWPEPrototypeTexture(wpe_webgpu_device*, const TextureDescriptor&);

} // namespace WebCore::WebGPU
