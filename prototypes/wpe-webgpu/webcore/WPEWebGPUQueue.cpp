#include "config.h"
#include "WPEWebGPUQueue.h"

#include "WPEWebGPUBuffer.h"
#include "WPEWebGPUDevice.h"
#include <WebCore/NativeImage.h>

namespace WebCore::WebGPU {

namespace {

class WPEPrototypeQueue final : public Queue {
public:
    explicit WPEPrototypeQueue(WPEPrototypeDeviceState& state)
        : m_state(state)
    {
    }

private:
    void submit(Vector<Ref<CommandBuffer>>&& commands) final
    {
        if (!commands.isEmpty()) {
            m_state->reportValidationError("WPE WebGPU command buffers are not supported"_s);
            return;
        }
        m_state->waitForQueue();
    }

    void onSubmittedWorkDone(CompletionHandler<void()>&& callback) final
    {
        // The native wait submits a real queue marker, flushes pending writes,
        // and waits for that marker. The backing interface has no failure
        // parameter; on failure, the state reports an error and loses the
        // device before completing this callback.
        m_state->waitForQueue();
        callback();
    }

    void writeBuffer(const Buffer& buffer, Size64 destinationOffset, std::span<const uint8_t> source, Size64 dataOffset, std::optional<Size64> size) final
    {
        if (dataOffset > source.size()) {
            m_state->reportValidationError("Invalid WPE WebGPU writeBuffer source offset"_s);
            return;
        }
        auto length = size.value_or(source.size() - dataOffset);
        if (length > source.size() - dataOffset || length % 4 || destinationOffset % 4) {
            m_state->reportValidationError("Invalid WPE WebGPU writeBuffer range or alignment"_s);
            return;
        }
        if (!m_state->native() || !m_state->ownsBuffer(buffer)) {
            m_state->reportValidationError("WPE WebGPU buffer does not belong to this live device"_s);
            return;
        }

        // Membership is recorded exclusively by createBuffer after it creates
        // a WPEWebGPUBuffer for this device. Never cast an unrelated backing.
        auto& backing = static_cast<const WPEWebGPUBuffer&>(buffer);
        if (!backing.write(m_state->native(), destinationOffset, source.subspan(static_cast<size_t>(dataOffset), static_cast<size_t>(length))))
            m_state->reportInternalError("Native WPE WebGPU buffer write failed or was rejected"_s);
    }

    void writeBufferNoCopy(const Buffer& buffer, Size64 destinationOffset, std::span<uint8_t> source, Size64 dataOffset, std::optional<Size64> size) final
    {
        // The native write copies source data before returning. In particular
        // the IPC shared-memory source need not remain live after this call.
        writeBuffer(buffer, destinationOffset, source, dataOffset, size);
    }

    void writeTexture(const ImageCopyTexture&, std::span<const uint8_t>, const ImageDataLayout&, const Extent3D&) final
    {
        m_state->reportValidationError("WPE WebGPU textures are not supported"_s);
    }

    void writeTexture(const ImageCopyTexture&, std::span<uint8_t>, const ImageDataLayout&, const Extent3D&) final
    {
        m_state->reportValidationError("WPE WebGPU textures are not supported"_s);
    }

    void copyExternalImageToTexture(const ImageCopyExternalImage&, const ImageCopyTextureTagged&, const Extent3D&) final
    {
        m_state->reportValidationError("WPE WebGPU external images are not supported"_s);
    }

    RefPtr<NativeImage> getNativeImage(VideoFrame&) final
    {
        m_state->reportValidationError("WPE WebGPU video images are not supported"_s);
        return nullptr;
    }

    void setLabelInternal(const String&) final { }

    const Ref<WPEPrototypeDeviceState> m_state;
};

} // anonymous namespace

Ref<Queue> createWPEPrototypeQueue(WPEPrototypeDeviceState& state)
{
    return adoptRef(*new WPEPrototypeQueue(state));
}

} // namespace WebCore::WebGPU
