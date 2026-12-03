#pragma once

#include <optional>
#include <wtf/Ref.h>

namespace WebCore::WebGPU {

class Buffer;
class Texture;
class TextureView;
class WPEPrototypeDeviceState;
struct BufferDescriptor;
struct TextureDescriptor;
struct TextureViewDescriptor;

// The caller reports the creation failure. These objects never enter the
// device's native resource sets.
Ref<Buffer> createWPEInvalidBuffer(WPEPrototypeDeviceState&, const BufferDescriptor&);
Ref<Texture> createWPEInvalidTexture(WPEPrototypeDeviceState&, const TextureDescriptor&);

// Reports a validation error for the failed view creation.
Ref<TextureView> createWPEInvalidTextureView(WPEPrototypeDeviceState&, const std::optional<TextureViewDescriptor>&);

} // namespace WebCore::WebGPU
