// WPE WebGPU DOM canvas prototype. The display buffer is never recycled.
#include "config.h"
#include "GPUCanvasContext.h"

#include "ContextDestructionObserverInlines.h"
#include "CoordinatedPlatformLayer.h"
#include "CoordinatedPlatformLayerBufferDMABuf.h"
#include "DMABufBuffer.h"
#include "ExceptionOr.h"
#include "GPU.h"
#include "GPUCanvasConfiguration.h"
#include "GPUCompositorIntegration.h"
#include "GPUPresentationContext.h"
#include "GPUPresentationContextDescriptor.h"
#include "HTMLCanvasElement.h"
#include "Settings.h"
#include "TextureMapperFlags.h"
#include <wtf/TZoneMallocInlines.h>

namespace WebCore {

namespace {

// Unlike the ordinary coordinated delegate, a null buffer is an explicit
// update: unconfigure/resize must remove the previously displayed frame.
class WPECanvasDisplayDelegate final : public GraphicsLayerContentsDisplayDelegate {
public:
    static Ref<WPECanvasDisplayDelegate> create()
    {
        return adoptRef(*new WPECanvasDisplayDelegate);
    }

    void setDisplayBuffer(std::unique_ptr<CoordinatedPlatformLayerBuffer>&& buffer) final
    {
        m_buffer = WTF::move(buffer);
        m_pending = true;
    }

    bool display(CoordinatedPlatformLayer& layer, std::optional<Damage>&& damage) final
    {
        assertIsHeld(layer.lock());
        if (!std::exchange(m_pending, false))
            return false;
        layer.setContentsBuffer(WTF::move(m_buffer), WTF::move(damage));
        return true;
    }

private:
    std::unique_ptr<CoordinatedPlatformLayerBuffer> m_buffer;
    bool m_pending { false };
};

static bool supportsCanvasFormats(const GPUCanvasConfiguration& configuration)
{
    if (configuration.viewFormats.size() > 1)
        return false;
    switch (configuration.format) {
    case GPUTextureFormat::Rgba8unorm:
        return configuration.viewFormats.isEmpty() || configuration.viewFormats[0] == GPUTextureFormat::Rgba8unormSRGB;
    case GPUTextureFormat::Bgra8unorm:
        return configuration.viewFormats.isEmpty() || configuration.viewFormats[0] == GPUTextureFormat::Bgra8unormSRGB;
    default:
        return false;
    }
}

static bool supportsConfiguration(const GPUCanvasConfiguration& configuration)
{
    constexpr auto supportedUsage = GPUTextureUsage::RENDER_ATTACHMENT | GPUTextureUsage::COPY_SRC;
    return supportsCanvasFormats(configuration)
        && configuration.colorSpace == PredefinedColorSpace::SRGB
        && configuration.toneMapping.mode == GPUCanvasToneMappingMode::Standard
        && (configuration.usage & GPUTextureUsage::RENDER_ATTACHMENT)
        && !(configuration.usage & ~supportedUsage);
}

class WPEGPUCanvasContext final : public GPUCanvasContext {
    WTF_MAKE_TZONE_ALLOCATED(WPEGPUCanvasContext);
public:
    WPEGPUCanvasContext(CanvasBase& canvas, Ref<GPUCompositorIntegration>&& compositor, Ref<GPUPresentationContext>&& presentation)
        : GPUCanvasContext(canvas)
        , m_compositor(WTF::move(compositor))
        , m_presentation(WTF::move(presentation))
    {
    }

private:
    CanvasType canvas() final
    {
#if ENABLE(OFFSCREEN_CANVAS)
        if (auto* offscreen = dynamicDowncast<OffscreenCanvas>(canvasBase()))
            return Ref { *offscreen };
#endif
        return Ref { downcast<HTMLCanvasElement>(canvasBase()) };
    }

    ExceptionOr<void> configure(GPUCanvasConfiguration&& configuration) final
    {
        if (g_strcmp0(g_getenv("WPE_WEBGPU_PROBE_CONSOLE"), "1") == 0)
            g_printerr("WPE WebGPU configure: format=%u usage=%u alpha=%u supported=%d\n", static_cast<unsigned>(configuration.format), configuration.usage, static_cast<unsigned>(configuration.alphaMode), supportsConfiguration(configuration));
        if (!supportsConfiguration(configuration))
            return Exception { ExceptionCode::TypeError, "Unsupported WPE WebGPU canvas configuration (requires RGBA8 or BGRA8, sRGB, standard tone mapping, no view formats or one matching sRGB view format, and render attachment with optional copy source)"_s };
        reset();
        if (!configureDrawingBuffer(configuration)) {
            markCanvasChanged();
            return Exception { ExceptionCode::OperationError, "Unable to configure WPE WebGPU drawing buffer"_s };
        }
        m_configuration = WTF::move(configuration);
        markCanvasChanged();
        return { };
    }

    void unconfigure() final
    {
        reset();
        markCanvasChanged();
    }

    std::optional<GPUCanvasConfiguration> getConfiguration() const final
    {
        return m_configuration;
    }

    ExceptionOr<Ref<GPUTexture>> getCurrentTexture() final
    {
        if (!m_configuration || !m_hasDrawingBuffer)
            return Exception { ExceptionCode::InvalidStateError, "WPE WebGPU canvas has no configured drawing buffer"_s };
        auto texture = m_presentation->getCurrentTexture(0);
        if (!texture)
            return Exception { ExceptionCode::OperationError, "Unable to acquire WPE WebGPU drawing texture"_s };
        m_needsDisplay = true;
        markCanvasChanged();
#if ENABLE(OFFSCREEN_CANVAS)
        // Document preparation only visits HTML canvases. A standalone
        // OffscreenCanvas needs a task to expire the drawing texture too.
        if (canvasBase().isOffscreenCanvas() && !m_offscreenPrepareScheduled) {
            m_offscreenPrepareScheduled = true;
            ActiveDOMObject::queueTaskKeepingObjectAlive(*this, TaskSource::WebGPU, [](auto& context) {
                context.m_offscreenPrepareScheduled = false;
                context.prepareForDisplay();
            });
        }
#endif
        return texture.releaseNonNull();
    }

    void didUpdateCanvasSizeProperties(bool sizeChanged) final
    {
        if (!m_configuration || !sizeChanged)
            return;
        auto configuration = WTF::move(*m_configuration);
        reset();
        // A zero-sized canvas has no drawing texture. Retain its settings so
        // resizing back to a nonempty extent can recreate the drawing buffer.
        if (configureDrawingBuffer(configuration))
            m_configuration = WTF::move(configuration);
        markCanvasChanged();
    }

    bool configureDrawingBuffer(const GPUCanvasConfiguration& configuration)
    {
        const auto size = canvasBase().size();
        if (size.isEmpty())
            return true;
        if (!m_compositor->backing().setDrawingBufferSize(size.width(), size.height()))
            return false;
        if (!m_presentation->configure(configuration, size.width(), size.height(), true)) {
            m_presentation->unconfigure();
            return false;
        }
        m_hasDrawingBuffer = true;
        return true;
    }

    void reset()
    {
        if (std::exchange(m_hasDrawingBuffer, false))
            m_presentation->unconfigure();
        m_configuration.reset();
        m_needsDisplay = false;
        m_hasDisplayedFrame = false;
        m_displayDelegate->setDisplayBuffer(nullptr);
    }

    void stop() final { reset(); }
    bool needsPreparationForDisplay() const final { return true; }
    bool compositingResultsNeedUpdating() const final { return m_needsDisplay; }

    RefPtr<GraphicsLayerContentsDisplayDelegate> layerContentsDisplayDelegate() final
    {
        return m_displayDelegate.ptr();
    }

    void prepareForDisplay() final
    {
        if (!std::exchange(m_needsDisplay, false))
            return;

        // takeDisplayBuffer waits for GPU completion and transfers an owned
        // DMA-BUF. Present afterwards, including on failure, to expire the
        // drawing texture in both the DOM and remote presentation context.
        auto attributes = m_compositor->backing().takeDisplayBuffer();
        m_presentation->present(0, true);
        m_hasDisplayedFrame = !!attributes;
        if (!attributes) {
            m_displayDelegate->setDisplayBuffer(nullptr);
            return;
        }
        if (!m_reportedHandoff && g_strcmp0(g_getenv("WPE_WEBGPU_PROBE_CONSOLE"), "1") == 0) {
            g_printerr("WPE WebGPU %s canvas display handoff: %dx%d fourcc=0x%x\n", htmlCanvas() ? "HTML" : "offscreen", attributes->size.width(), attributes->size.height(), attributes->fourcc.value);
            m_reportedHandoff = true;
        }
        OptionSet<TextureMapperFlags> flags;
        if (!isConfiguredOpaque())
            flags.add(TextureMapperFlags::ShouldBlend);
        m_displayDelegate->setDisplayBuffer(CoordinatedPlatformLayerBufferDMABuf::create(
            DMABufBuffer::create(WTF::move(*attributes)), flags, nullptr));
    }

    bool isSurfaceBufferTransparentBlack(SurfaceBuffer surface) const final
    {
        return surface == SurfaceBuffer::DisplayBuffer ? !m_hasDisplayedFrame : !m_needsDisplay;
    }

    // A configured canvas has no supported CPU snapshot or ImageBitmap
    // transfer path. Returning null makes those operations fail closed.
    RefPtr<ImageBuffer> surfaceBufferToImageBuffer(SurfaceBuffer) final { return nullptr; }
    RefPtr<ImageBuffer> transferToImageBuffer() final { return nullptr; }
    bool isOpaque() const final { return m_hasDisplayedFrame && isConfiguredOpaque(); }
    bool isConfiguredOpaque() const { return m_configuration && m_configuration->alphaMode == GPUCanvasAlphaMode::Opaque; }

    const Ref<GPUCompositorIntegration> m_compositor;
    const Ref<GPUPresentationContext> m_presentation;
    const Ref<WPECanvasDisplayDelegate> m_displayDelegate { WPECanvasDisplayDelegate::create() };
    std::optional<GPUCanvasConfiguration> m_configuration;
    bool m_hasDrawingBuffer { false };
    bool m_needsDisplay { false };
    bool m_hasDisplayedFrame { false };
    bool m_reportedHandoff { false };
#if ENABLE(OFFSCREEN_CANVAS)
    bool m_offscreenPrepareScheduled { false };
#endif
};

WTF_MAKE_TZONE_ALLOCATED_IMPL(WPEGPUCanvasContext);

} // namespace

std::unique_ptr<GPUCanvasContext> GPUCanvasContext::create(CanvasBase& canvas, GPU& gpu, Document*)
{
    auto* contextOwner = canvas.scriptExecutionContext();
    if (!contextOwner || !contextOwner->isSecureContext() || !contextOwner->settingsValues().webGPUEnabled)
        return nullptr;
    auto compositor = gpu.createCompositorIntegration();
    if (!compositor)
        return nullptr;
    auto presentation = gpu.createPresentationContext({ *compositor });
    if (!presentation)
        return nullptr;
    auto context = std::unique_ptr<WPEGPUCanvasContext> { new WPEGPUCanvasContext(canvas, compositor.releaseNonNull(), presentation.releaseNonNull()) };
    context->suspendIfNeeded();
    return context;
}

} // namespace WebCore
