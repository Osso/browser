#include "config.h"
#include "WPEWebGPUStorageErrors.h"

#include "WPEWebGPUDevice.h"
#include <WebCore/WebGPUBufferDescriptor.h>
#include <WebCore/WebGPUTextureDescriptor.h>
#include <WebCore/WebGPUTextureViewDescriptor.h>

namespace WebCore::WebGPU {

namespace {

class WPEInvalidBuffer final : public Buffer {
public:
    explicit WPEInvalidBuffer(WPEPrototypeDeviceState& state)
        : m_state(state)
    {
    }

private:
    void mapAsync(MapModeFlags, Size64, std::optional<Size64>, CompletionHandler<void(bool)>&& callback) final
    {
        generateAValidationError();
        callback(false);
    }

    void getMappedRange(Size64, std::optional<Size64>, NOESCAPE const Function<void(std::span<uint8_t>)>& callback) final
    {
        generateAValidationError();
        callback({ });
    }

    void unmap() final { }
    void destroy() final { }

    void generateAValidationError() final
    {
        m_state->reportValidationError("Operation on an invalid WPE WebGPU buffer"_s);
    }

    std::span<uint8_t> getBufferContents() final
    {
        generateAValidationError();
        return { };
    }

    void copyFrom(std::span<const uint8_t>, size_t) final { generateAValidationError(); }
    void setLabelInternal(const String&) final { }

    const Ref<WPEPrototypeDeviceState> m_state;
};

class WPEInvalidTexture final : public Texture {
public:
    explicit WPEInvalidTexture(WPEPrototypeDeviceState& state)
        : m_state(state)
    {
    }

private:
    RefPtr<TextureView> createView(const std::optional<TextureViewDescriptor>& descriptor) final
    {
        return createWPEInvalidTextureView(m_state.get(), descriptor);
    }

    void destroy() final { }
    void undestroy() final { m_state->reportValidationError("Cannot restore an invalid WPE WebGPU texture"_s); }
    void setLabelInternal(const String&) final { }

    const Ref<WPEPrototypeDeviceState> m_state;
};

class WPEInvalidTextureView final : public TextureView {
private:
    void setLabelInternal(const String&) final { }
};

} // anonymous namespace

Ref<Buffer> createWPEInvalidBuffer(WPEPrototypeDeviceState& state, const BufferDescriptor& descriptor)
{
    // Even for mappedAtCreation, invalid buffers have no staging allocation.
    // RemoteBuffer may mark them mapped, but ranges stay empty and uploads fail.
    auto buffer = adoptRef(*new WPEInvalidBuffer(state));
    buffer->setLabel(String { descriptor.label });
    return buffer;
}

Ref<Texture> createWPEInvalidTexture(WPEPrototypeDeviceState& state, const TextureDescriptor& descriptor)
{
    auto texture = adoptRef(*new WPEInvalidTexture(state));
    texture->setLabel(String { descriptor.label });
    return texture;
}

Ref<TextureView> createWPEInvalidTextureView(WPEPrototypeDeviceState& state, const std::optional<TextureViewDescriptor>& descriptor)
{
    auto view = adoptRef(*new WPEInvalidTextureView);
    if (descriptor)
        view->setLabel(String { descriptor->label });
    state.reportValidationError("WPE WebGPU texture view creation failed"_s);
    return view;
}

} // namespace WebCore::WebGPU
