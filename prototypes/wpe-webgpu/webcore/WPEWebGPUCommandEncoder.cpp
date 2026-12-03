#include "config.h"
#include "WPEWebGPUCommandEncoder.h"

#include "WPEWebGPUDevice.h"
#include "WPEWebGPUTexture.h"
#include <memory>
#include <wpe_webgpu_command.h>

namespace WebCore::WebGPU {

namespace {

using NativeEncoder = std::unique_ptr<wpe_webgpu_command_encoder, decltype(&wpe_webgpu_command_encoder_release)>;

class WPEPrototypeCommandEncoder final : public CommandEncoder {
public:
    WPEPrototypeCommandEncoder(WPEPrototypeDeviceState& state, NativeEncoder&& encoder)
        : m_state(state)
        , m_encoder(WTF::move(encoder))
    {
    }

private:
    void invalidate(const String& message)
    {
        m_encoder.reset();
        m_state->reportValidationError(message);
    }

    bool validateRecording()
    {
        if (m_encoder && m_state->native())
            return true;
        invalidate("WPE WebGPU command encoder is invalid, finished, or its device is lost"_s);
        return false;
    }

    void copyBufferToBuffer(const Buffer& source, Size64 sourceOffset, const Buffer& destination, Size64 destinationOffset, Size64 size) final
    {
        if (!validateRecording())
            return;
        auto* nativeSource = m_state->nativeBuffer(source);
        auto* nativeDestination = m_state->nativeBuffer(destination);
        if (!nativeSource || !nativeDestination) {
            invalidate("WPE WebGPU copy buffers must belong to the encoder device"_s);
            return;
        }
        if (!wpe_webgpu_command_encoder_copy_buffer_to_buffer(m_encoder.get(), nativeSource, sourceOffset, nativeDestination, destinationOffset, size))
            invalidate("Native WPE WebGPU buffer copy was rejected"_s);
    }

    RefPtr<CommandBuffer> finish(const CommandBufferDescriptor& descriptor) final
    {
        if (!validateRecording())
            return nullptr;
        auto* native = wpe_webgpu_command_encoder_finish(m_encoder.get());
        m_encoder.reset();
        if (!native) {
            m_state->reportValidationError("Native WPE WebGPU command encoder finish failed"_s);
            return nullptr;
        }
        auto commandBuffer = m_state->adoptCommandBuffer(native);
        if (commandBuffer)
            commandBuffer->setLabel(String { descriptor.label });
        return commandBuffer;
    }

    RefPtr<RenderPassEncoder> beginRenderPass(const RenderPassDescriptor&) final
    {
        invalidate("WPE WebGPU render passes are not supported"_s);
        return nullptr;
    }

    RefPtr<ComputePassEncoder> beginComputePass(const std::optional<ComputePassDescriptor>&) final
    {
        invalidate("WPE WebGPU compute passes are not supported"_s);
        return nullptr;
    }

    void copyBufferToTexture(const ImageCopyBuffer&, const ImageCopyTexture&, const Extent3D&) final
    {
        invalidate("WPE WebGPU buffer-to-texture copies are not supported"_s);
    }

    void copyTextureToBuffer(const ImageCopyTexture& source, const ImageCopyBuffer& destination, const Extent3D& size) final
    {
        if (!validateRecording())
            return;
        auto region = resolveWPEPrototypeTextureRegion(source, size);
        if (!region || (destination.rowsPerImage && *destination.rowsPerImage < region->height) || (destination.bytesPerRow && !*destination.bytesPerRow)) {
            invalidate("Invalid WPE WebGPU 2D texture copy layout"_s);
            return;
        }
        if (!wpe_webgpu_command_encoder_copy_texture_to_buffer(m_encoder.get(), m_state->nativeTexture(source.texture.get()), m_state->nativeBuffer(destination.buffer.get()), region->x, region->y, region->width, region->height, destination.offset, destination.bytesPerRow.value_or(0)))
            invalidate("Native WPE WebGPU texture copy was rejected"_s);
    }

    void copyTextureToTexture(const ImageCopyTexture&, const ImageCopyTexture&, const Extent3D&) final
    {
        invalidate("WPE WebGPU texture-to-texture copies are not supported"_s);
    }

    void clearBuffer(const Buffer&, Size64, std::optional<Size64>) final
    {
        invalidate("WPE WebGPU buffer clears are not supported"_s);
    }

    void pushDebugGroup(String&&) final
    {
        invalidate("WPE WebGPU debug groups are not supported"_s);
    }

    void popDebugGroup() final
    {
        invalidate("WPE WebGPU debug groups are not supported"_s);
    }

    void insertDebugMarker(String&&) final
    {
        invalidate("WPE WebGPU debug markers are not supported"_s);
    }

    void writeTimestamp(const QuerySet&, Size32) final
    {
        invalidate("WPE WebGPU timestamps are not supported"_s);
    }

    void resolveQuerySet(const QuerySet&, Size32, Size32, const Buffer&, Size64) final
    {
        invalidate("WPE WebGPU query resolution is not supported"_s);
    }

    void setLabelInternal(const String&) final { }

    const Ref<WPEPrototypeDeviceState> m_state;
    NativeEncoder m_encoder;
};

} // anonymous namespace

RefPtr<CommandEncoder> createWPEPrototypeCommandEncoder(WPEPrototypeDeviceState& state)
{
    if (!state.native()) {
        state.reportValidationError("Cannot create a WPE WebGPU command encoder on a lost device"_s);
        return nullptr;
    }
    NativeEncoder encoder(wpe_webgpu_command_encoder_create(state.native()), wpe_webgpu_command_encoder_release);
    if (!encoder) {
        state.reportInternalError("Native WPE WebGPU command encoder creation failed"_s);
        return nullptr;
    }
    return adoptRef(*new WPEPrototypeCommandEncoder(state, WTF::move(encoder)));
}

} // namespace WebCore::WebGPU
