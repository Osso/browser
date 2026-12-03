#include "config.h"
#include "WPEWebGPUAdapterPrototype.h"
#include "WPEWebGPUSurface.h"
#include <WebCore/WebGPUPresentationContextDescriptor.h>

#include "WPEWebGPULimits.h"
#include "WPEWebGPUPrivateDevice.h"

#include <WebCore/WebGPUAdapter.h>
#include <WebCore/WebGPUCompositorIntegration.h>
#include <WebCore/WebGPUDevice.h>
#include <WebCore/WebGPUPresentationContext.h>
#include <memory>
#include <wpe_webgpu_native.h>
#include <wtf/ThreadSafeRefCounted.h>
#include <wtf/WeakHashSet.h>

namespace WebCore::WebGPU {

namespace {

using NativeAdapter = std::unique_ptr<wpe_webgpu_adapter, decltype(&wpe_webgpu_adapter_destroy)>;

class WPEPrototypeAdapter final : public Adapter {
public:
    static RefPtr<WPEPrototypeAdapter> create(const RequestAdapterOptions& options)
    {
        if (options.xrCompatible)
            return nullptr;

        uint32_t powerPreference = WPE_WEBGPU_POWER_DEFAULT;
        if (options.powerPreference)
            powerPreference = *options.powerPreference == PowerPreference::LowPower ? WPE_WEBGPU_POWER_LOW : WPE_WEBGPU_POWER_HIGH;

        NativeAdapter backing(wpe_webgpu_adapter_create(powerPreference, options.forceFallbackAdapter), wpe_webgpu_adapter_destroy);
        if (!backing)
            return nullptr;

        auto* nativeName = wpe_webgpu_adapter_name(backing.get());
        auto* nativeLimits = wpe_webgpu_adapter_limits(backing.get());
        if (!nativeName || !nativeLimits)
            return nullptr;

        auto name = String::fromUTF8(nativeName);
        if (name.isNull())
            return nullptr;

        auto features = SupportedFeatures::create(Vector<String> { });
        auto limits = createWPESupportedLimits(*nativeLimits);
        return adoptRef(*new WPEPrototypeAdapter(WTF::move(backing), WTF::move(name), features, limits));
    }

private:
    // The native probe rejects fallback adapters and does not expose subgroups.
    WPEPrototypeAdapter(NativeAdapter&& backing, String&& name, SupportedFeatures& features, SupportedLimits& limits)
        : Adapter(WTF::move(name), features, limits, false, 0, 0)
        , m_backing(WTF::move(backing))
    {
    }

    bool xrCompatible() final { return false; }
    void requestDevice(const DeviceDescriptor& descriptor, CompletionHandler<void(RefPtr<Device>&&)>&& callback) final
    {
        callback(createWPEPageDevice(m_backing.get(), descriptor));
    }

    NativeAdapter m_backing;
};

class WPEPrototypeGPU final : public GPU, public ThreadSafeRefCounted<WPEPrototypeGPU> {
public:
    void ref() const final { ThreadSafeRefCounted::ref(); }
    void deref() const final { ThreadSafeRefCounted::deref(); }

private:
    void requestAdapter(const RequestAdapterOptions& options, CompletionHandler<void(RefPtr<Adapter>&&)>&& callback) final
    {
        auto adapter = WPEPrototypeAdapter::create(options);
        if (adapter)
            m_adapters.add(*adapter);
        callback(WTF::move(adapter));
    }

    RefPtr<PresentationContext> createPresentationContext(const PresentationContextDescriptor& descriptor) final
    {
        if (!m_compositors.contains(descriptor.compositorIntegration.get()))
            return nullptr;
        auto context = createWPEPresentationContext(descriptor.compositorIntegration.get());
        if (context)
            m_surfaces.add(*context);
        return context;
    }

    RefPtr<CompositorIntegration> createCompositorIntegration() final
    {
        auto compositor = createWPECompositorIntegration();
        m_compositors.add(compositor.get());
        return compositor;
    }

    // WPE displays the exported DMA-BUF rather than painting a CPU snapshot.
    void paintToCanvas(NativeImage&, const IntSize&, GraphicsContext&) final { }

    bool isValid(const Adapter& adapter) const final { return m_adapters.contains(adapter); }
    bool isValid(const CompositorIntegration& integration) const final { return m_compositors.contains(integration); }
    bool isValid(const Buffer&) const final { return false; }
    bool isValid(const BindGroup&) const final { return false; }
    bool isValid(const BindGroupLayout&) const final { return false; }
    bool isValid(const CommandBuffer&) const final { return false; }
    bool isValid(const CommandEncoder&) const final { return false; }
    bool isValid(const ComputePassEncoder&) const final { return false; }
    bool isValid(const ComputePipeline&) const final { return false; }
    bool isValid(const Device&) const final { return false; }
    bool isValid(const ExternalTexture&) const final { return false; }
    bool isValid(const PipelineLayout&) const final { return false; }
    bool isValid(const PresentationContext& context) const final { return m_surfaces.contains(context); }
    bool isValid(const QuerySet&) const final { return false; }
    bool isValid(const Queue&) const final { return false; }
    bool isValid(const RenderBundleEncoder&) const final { return false; }
    bool isValid(const RenderBundle&) const final { return false; }
    bool isValid(const RenderPassEncoder&) const final { return false; }
    bool isValid(const RenderPipeline&) const final { return false; }
    bool isValid(const Sampler&) const final { return false; }
    bool isValid(const ShaderModule&) const final { return false; }
    bool isValid(const Texture&) const final { return false; }
    bool isValid(const TextureView&) const final { return false; }
    bool isValid(const XRBinding&) const final { return false; }
    bool isValid(const XRSubImage&) const final { return false; }
    bool isValid(const XRProjectionLayer&) const final { return false; }
    bool isValid(const XRView&) const final { return false; }

    WeakHashSet<Adapter> m_adapters;
    WeakHashSet<CompositorIntegration> m_compositors;
    WeakHashSet<PresentationContext> m_surfaces;
};

} // anonymous namespace

RefPtr<GPU> createWPEPrototypeGPU()
{
    return adoptRef(*new WPEPrototypeGPU);
}

} // namespace WebCore::WebGPU
