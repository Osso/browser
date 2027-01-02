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

Ref<TextureView> createWPEInvalidTextureView(const std::optional<TextureViewDescriptor>&);

} // namespace WebCore::WebGPU
