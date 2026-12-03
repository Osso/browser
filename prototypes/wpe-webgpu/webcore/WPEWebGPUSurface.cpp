#include "config.h"
#include "WPEWebGPUSurface.h"

#include "WPEWebGPUDevice.h"
#include "WPEWebGPUPrivateDevice.h"
#include <WebCore/DMABufBufferAttributes.h>
#include <WebCore/NativeImage.h>
#include <WebCore/WebGPUCanvasConfiguration.h>
#include <limits>
#include <utility>

namespace WebCore::WebGPU {

namespace {

bool supportsSize(const WPEPrototypeDeviceState& state, const IntSize& size)
{
    auto* limits = wpe_webgpu_device_limits(state.native());
    return limits && !size.isEmpty()
        && static_cast<uint32_t>(size.width()) <= limits->maxTextureDimension2D
        && static_cast<uint32_t>(size.height()) <= limits->maxTextureDimension2D;
}

bool supportsConfiguration(const CanvasConfiguration& configuration, std::optional<TextureFormat> viewFormat)
{
    constexpr TextureUsageFlags renderAndCopy { TextureUsage::RenderAttachment, TextureUsage::CopySource };
    return configuration.viewFormats.size() <= 1
        && supportsWPEPresentTextureFormat(configuration.format, viewFormat)
        && (configuration.usage == TextureUsageFlags { TextureUsage::RenderAttachment } || configuration.usage == renderAndCopy)
        && configuration.colorSpace == PredefinedColorSpace::SRGB
        && configuration.toneMappingMode == CanvasToneMappingMode::Standard
        && configuration.compositingAlphaMode == CanvasAlphaMode::Opaque;
}

class WPECompositorIntegration final : public CompositorIntegration {
public:
    const IntSize& drawingBufferSize() const { return m_size; }
    RefPtr<PresentationContext> createPresentationContext();

private:
    bool setDrawingBufferSize(uint32_t, uint32_t) final;
    std::optional<DMABufBufferAttributes> takeDisplayBuffer() final;
    // DMA-BUF ownership is transferred only by takeDisplayBuffer().
    void prepareForDisplay(uint32_t, CompletionHandler<void()>&& completion) final { completion(); }
    void withDisplayBufferAsNativeImage(uint32_t, Function<void(NativeImage*)> completion) final { completion(nullptr); }
    void paintCompositedResultsToCanvas(ImageBuffer&, uint32_t) final { }
    void updateContentsHeadroom(float) final { }

    IntSize m_size;
    WeakPtr<PresentationContext> m_context;
};

class WPEPresentationContext final : public PresentationContext {
public:
    explicit WPEPresentationContext(WPECompositorIntegration& compositor)
        : m_compositor(compositor)
    {
    }

    ~WPEPresentationContext() final { expireTexture(); }

    void expireTexture()
    {
        if (auto texture = std::exchange(m_currentTexture, nullptr))
            texture->destroy();
        m_frameConsumed = false;
    }

    bool supportsDrawingBufferSize() const
    {
        if (!m_configuration)
            return true;
        auto state = liveDeviceState();
        return state && supportsSize(*state, m_compositor->drawingBufferSize());
    }

    std::optional<DMABufBufferAttributes> takeDisplayBuffer()
    {
        auto texture = std::exchange(m_currentTexture, nullptr);
        if (!texture)
            return std::nullopt;

        m_frameConsumed = true;
        auto state = liveDeviceState();
        wpe_webgpu_dmabuf_frame frame { -1, 0, 0, 0, 0, 0, 0 };
        // The native export waits for queue completion and accepts only a
        // successfully submitted stored color pass on this exact allocation.
        bool exported = state && state->exportSubmittedFrame(*texture, frame);
        // Even a rejected handoff must not leave a writable stale canvas texture.
        texture->destroy();
        if (!exported)
            return std::nullopt;

        DMABufBufferAttributes attributes;
        attributes.size = { static_cast<int>(frame.width), static_cast<int>(frame.height) };
        attributes.fourcc = FourCC { frame.format };
        attributes.fds.append(UnixFileDescriptor { frame.fd, UnixFileDescriptor::Adopt });
        attributes.offsets.append(frame.offset);
        attributes.strides.append(frame.stride);
        attributes.modifier = frame.modifier;
        return attributes;
    }

private:
    struct Configuration {
        WeakPtr<Device> device;
        TextureFormat format;
        TextureUsageFlags usage;
        std::optional<TextureFormat> viewFormat;
    };

    RefPtr<WPEPrototypeDeviceState> liveDeviceState() const
    {
        if (!m_configuration)
            return nullptr;
        RefPtr device = m_configuration->device.get();
        return device ? wpePresentDeviceState(*device) : nullptr;
    }

    bool configure(const CanvasConfiguration& configuration) final
    {
        unconfigure();
        WeakPtr<Device> weakDevice = configuration.device;
        RefPtr device = weakDevice.get();
        auto* state = device ? wpePresentDeviceState(*device) : nullptr;
        auto viewFormat = configuration.viewFormats.isEmpty() ? std::nullopt : std::optional { configuration.viewFormats[0] };
        if (!state || !supportsSize(*state, m_compositor->drawingBufferSize()) || !supportsConfiguration(configuration, viewFormat))
            return false;

        m_configuration = Configuration { WTF::move(weakDevice), configuration.format, configuration.usage, viewFormat };
        return true;
    }

    void unconfigure() final
    {
        expireTexture();
        m_configuration.reset();
    }

    void present(uint32_t, bool) final { expireTexture(); }

    RefPtr<Texture> getCurrentTexture(uint32_t frameIndex) final
    {
        auto state = liveDeviceState();
        if (!state || !supportsSize(*state, m_compositor->drawingBufferSize())) {
            expireTexture();
            return nullptr;
        }

        if (m_frameConsumed)
            return nullptr;
        if (m_currentTexture && m_frameIndex == frameIndex && state->isPresentTextureLive(*m_currentTexture))
            return m_currentTexture;

        expireTexture();
        auto& size = m_compositor->drawingBufferSize();
        m_currentTexture = state->createPresentTexture(size.width(), size.height(), m_configuration->usage, m_configuration->format, m_configuration->viewFormat);
        m_frameIndex = frameIndex;
        return m_currentTexture;
    }

    RefPtr<NativeImage> getMetalTextureAsNativeImage(uint32_t, bool& isIOSurfaceSupportedFormat) final
    {
        isIOSurfaceSupportedFormat = false;
        return nullptr;
    }

    const Ref<WPECompositorIntegration> m_compositor;
    std::optional<Configuration> m_configuration;
    RefPtr<Texture> m_currentTexture;
    uint32_t m_frameIndex { 0 };
    bool m_frameConsumed { false };
};

RefPtr<PresentationContext> WPECompositorIntegration::createPresentationContext()
{
    if (m_context)
        return nullptr;
    auto context = adoptRef(*new WPEPresentationContext(*this));
    m_context = static_cast<PresentationContext&>(context.get());
    return context;
}

bool WPECompositorIntegration::setDrawingBufferSize(uint32_t width, uint32_t height)
{
    constexpr auto maximumDimension = static_cast<uint32_t>(std::numeric_limits<int>::max());
    IntSize size;
    if (width && height && width <= maximumDimension && height <= maximumDimension)
        size = { static_cast<int>(width), static_cast<int>(height) };

    RefPtr context = m_context.get();
    auto* presentation = static_cast<WPEPresentationContext*>(context.get());
    if (size != m_size) {
        if (presentation)
            presentation->expireTexture();
        m_size = size;
    }
    return !size.isEmpty() && (!presentation || presentation->supportsDrawingBufferSize());
}

std::optional<DMABufBufferAttributes> WPECompositorIntegration::takeDisplayBuffer()
{
    RefPtr context = m_context.get();
    if (!context)
        return std::nullopt;
    return static_cast<WPEPresentationContext&>(*context).takeDisplayBuffer();
}

} // anonymous namespace

Ref<CompositorIntegration> createWPECompositorIntegration()
{
    return adoptRef(*new WPECompositorIntegration);
}

RefPtr<PresentationContext> createWPEPresentationContext(CompositorIntegration& compositor)
{
    return static_cast<WPECompositorIntegration&>(compositor).createPresentationContext();
}

} // namespace WebCore::WebGPU
