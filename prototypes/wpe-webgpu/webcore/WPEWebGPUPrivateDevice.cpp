#include "config.h"
#include "WPEWebGPUPrivateDevice.h"

#include "WPEWebGPUCommandEncoder.h"
#include "WPEWebGPUPipelineErrors.h"
#include "WPEWebGPUStorageErrors.h"
#include "WPEWebGPUDevice.h"
#include "WPEWebGPULimits.h"
#include "WPEWebGPUQueue.h"
#include "WPEWebGPURenderBundle.h"
#include <WebCore/WebGPUBindGroup.h>
#include <WebCore/WebGPUBindGroupLayoutDescriptor.h>
#include <WebCore/WebGPUCommandEncoderDescriptor.h>
#include <WebCore/WebGPUDeviceDescriptor.h>
#include <WebCore/WebGPUExternalTexture.h>
#include <WebCore/WebGPUQuerySet.h>
#include <WebCore/WebGPURenderBundleEncoder.h>
#include <WebCore/WebGPUSampler.h>
#include <WebCore/WebGPUXRBinding.h>
#include <wtf/Scope.h>

namespace WebCore::WebGPU {

namespace {

struct DeviceBackings {
    Ref<Queue> queue;
    Ref<CommandEncoder> invalidEncoder;
    Ref<RenderPassEncoder> invalidRenderPass;
    Ref<ComputePassEncoder> invalidComputePass;
    Ref<CommandBuffer> invalidCommands;
    Ref<BindGroupLayout> emptyLayout;
};

std::optional<DeviceBackings> createDeviceBackings(WPEPrototypeDeviceState& state)
{
    auto queue = createWPEPrototypeQueue(state);
    // The passes stay open at finish, so neither they nor the commands are valid.
    state.pauseAllErrorReporting(true);
    auto resumeReporting = makeScopeExit([&] { state.pauseAllErrorReporting(false); });
    auto encoder = createWPEPrototypeCommandEncoder(state);
    if (!encoder)
        return std::nullopt;
    auto render = encoder->beginRenderPass({ });
    auto compute = encoder->beginComputePass(std::nullopt);
    auto commands = encoder->finish({ });
    auto empty = state.createBindGroupLayout({ });
    if (!render || !compute || !commands || !empty || !state.isValidBindGroupLayout(*empty))
        return std::nullopt;

    render->end();
    compute->end();
    queue->submit({ *commands });
    return DeviceBackings { WTF::move(queue), encoder.releaseNonNull(), render.releaseNonNull(), compute.releaseNonNull(), commands.releaseNonNull(), empty.releaseNonNull() };
}

class WPEPrivateDevice final : public Device {
public:
    WPEPrivateDevice(Ref<WPEPrototypeDeviceState>&& state, Ref<SupportedLimits>&& limits, DeviceBackings&& backings, bool canPresent)
        : Device(SupportedFeatures::create(Vector<String> { }), WTF::move(limits))
        , m_state(WTF::move(state))
        , m_backings(WTF::move(backings))
        , m_canPresent(canPresent)
    {
    }

    WPEPrototypeDeviceState* presentState() const { return wpe_webgpu_dmabuf_device_is_live(m_state->native()) ? m_state.ptr() : nullptr; }

private:
    bool isWPEPresentDevice() const final { return m_canPresent; }
    Ref<Queue> queue() final { return m_backings.queue; }
    void destroy() final
    {
        Ref state = m_state;
        state->lose(DeviceLostReason::Destroyed);
    }

    RefPtr<Buffer> createBuffer(const BufferDescriptor& descriptor) final
    {
        if (auto buffer = m_state->createBuffer(descriptor))
            return buffer;
        return createWPEInvalidBuffer(m_state, descriptor);
    }

    RefPtr<Texture> createTexture(const TextureDescriptor& descriptor) final
    {
        if (auto texture = m_state->createTexture(descriptor))
            return texture;
        return createWPEInvalidTexture(m_state, descriptor);
    }

    RefPtr<BindGroupLayout> createBindGroupLayout(const BindGroupLayoutDescriptor& descriptor) final
    {
        if (auto layout = m_state->createBindGroupLayout(descriptor))
            return layout;
        return createWPEInvalidBindGroupLayout();
    }

    RefPtr<PipelineLayout> createPipelineLayout(const PipelineLayoutDescriptor& descriptor) final
    {
        if (auto layout = m_state->createPipelineLayout(descriptor))
            return layout;
        return createWPEInvalidPipelineLayout();
    }

    RefPtr<ShaderModule> createShaderModule(const ShaderModuleDescriptor& descriptor) final
    {
        auto module = m_state->createShaderModule(descriptor);
        if (module)
            return WTF::move(*module);
        m_state->reportFailure(module.error());
        return createWPEInvalidShaderModule(module.error().message);
    }

    RefPtr<RenderPipeline> createRenderPipeline(const RenderPipelineDescriptor& descriptor) final
    {
        auto pipeline = m_state->createRenderPipeline(descriptor);
        if (pipeline)
            return WTF::move(*pipeline);
        m_state->reportFailure(pipeline.error());
        return createWPEInvalidRenderPipeline(m_state);
    }

    void createRenderPipelineAsync(const RenderPipelineDescriptor& descriptor, CompletionHandler<void(RefPtr<RenderPipeline>&&, String&&)>&& callback) final
    {
        auto pipeline = m_state->createRenderPipeline(descriptor);
        if (!pipeline)
            return callback(nullptr, WTF::move(pipeline.error().message));
        callback(WTF::move(*pipeline), ""_s);
    }

    RefPtr<CommandEncoder> createCommandEncoder(const std::optional<CommandEncoderDescriptor>& descriptor) final
    {
        auto encoder = createWPEPrototypeCommandEncoder(m_state);
        if (!encoder)
            return invalidCommandEncoder();
        if (descriptor)
            encoder->setLabel(String { descriptor->label });
        return encoder;
    }

    RefPtr<XRBinding> createXRBinding() final
    {
        m_state->reportValidationError("WPE WebGPU XR bindings are not supported"_s);
        return nullptr;
    }

    RefPtr<Sampler> createSampler(const SamplerDescriptor& descriptor) final
    {
        if (auto sampler = m_state->createSampler(descriptor))
            return sampler;
        return createWPEInvalidSampler();
    }

    RefPtr<ExternalTexture> importExternalTexture(const ExternalTextureDescriptor&) final
    {
        m_state->reportValidationError("WPE WebGPU external textures are not supported"_s);
        return nullptr;
    }

    RefPtr<BindGroup> createBindGroup(const BindGroupDescriptor& descriptor) final
    {
        if (auto group = m_state->createBindGroup(descriptor))
            return group;
        return createWPEInvalidBindGroup();
    }

    RefPtr<ComputePipeline> createComputePipeline(const ComputePipelineDescriptor& descriptor) final
    {
        auto pipeline = m_state->createComputePipeline(descriptor);
        if (pipeline)
            return WTF::move(*pipeline);
        m_state->reportFailure(pipeline.error());
        return createWPEInvalidComputePipeline(m_state);
    }

    void createComputePipelineAsync(const ComputePipelineDescriptor& descriptor, CompletionHandler<void(RefPtr<ComputePipeline>&&, String&&)>&& callback) final
    {
        auto pipeline = m_state->createComputePipeline(descriptor);
        if (!pipeline)
            return callback(nullptr, WTF::move(pipeline.error().message));
        callback(WTF::move(*pipeline), ""_s);
    }

    RefPtr<RenderBundleEncoder> createRenderBundleEncoder(const RenderBundleEncoderDescriptor& descriptor) final
    {
        return createWPEWebGPURenderBundleEncoder(m_state, descriptor);
    }

    RefPtr<QuerySet> createQuerySet(const QuerySetDescriptor& descriptor) final { return m_state->createQuerySet(descriptor); }

    void pushErrorScope(ErrorFilter filter) final { m_state->pushErrorScope(filter); }
    void popErrorScope(WPEPrototypeDeviceState::ErrorCallback&& callback) final { m_state->popErrorScope(WTF::move(callback)); }
    void resolveUncapturedErrorEvent(WPEPrototypeDeviceState::ErrorCallback&& callback) final
    {
        m_state->resolveUncapturedErrorEvent(WTF::move(callback));
    }
    void resolveDeviceLostPromise(WPEPrototypeDeviceState::LostCallback&& callback) final
    {
        m_state->resolveDeviceLostPromise(WTF::move(callback));
    }
    void pauseAllErrorReporting(bool pause) final { m_state->pauseAllErrorReporting(pause); }

    Ref<CommandEncoder> invalidCommandEncoder() final { return m_backings.invalidEncoder; }
    Ref<CommandBuffer> invalidCommandBuffer() final { return m_backings.invalidCommands; }
    Ref<RenderPassEncoder> invalidRenderPassEncoder() final { return m_backings.invalidRenderPass; }
    Ref<ComputePassEncoder> invalidComputePassEncoder() final { return m_backings.invalidComputePass; }
    Ref<BindGroupLayout> emptyBindGroupLayout() const final { return m_backings.emptyLayout; }

    void setLabelInternal(const String&) final { } // WebCore retains the label.

    // The backings may retain state, but state does not own the backings or device.
    const Ref<WPEPrototypeDeviceState> m_state;
    const DeviceBackings m_backings;
    const bool m_canPresent;
};

RefPtr<Device> wrapPrivateDevice(RefPtr<WPEPrototypeDeviceState>&& state, const String& label, bool canPresent)
{
    if (!state)
        return nullptr;
    auto* nativeLimits = wpe_webgpu_device_limits(state->native());
    if (!nativeLimits)
        return nullptr;
    auto limits = createWPESupportedLimits(*nativeLimits);
    auto backings = createDeviceBackings(*state);
    if (!backings)
        return nullptr;
    auto device = adoptRef(*new WPEPrivateDevice(state.releaseNonNull(), WTF::move(limits), WTF::move(*backings), canPresent));
    device->setLabel(String { label });
    return device;
}

} // anonymous namespace

RefPtr<Device> createWPEPrivateDevice(wpe_webgpu_adapter* adapter, const DeviceDescriptor& descriptor)
{
    return wrapPrivateDevice(createWPEPrototypeDeviceState(adapter, descriptor), descriptor.label, false);
}

RefPtr<Device> createWPEPrivatePresentDevice(wpe_webgpu_adapter* adapter, int renderNodeFD)
{
    return wrapPrivateDevice(createWPEPresentDeviceState(adapter, renderNodeFD), { }, true);
}

RefPtr<Device> createWPEPageDevice(wpe_webgpu_adapter* adapter, const DeviceDescriptor& descriptor)
{
    return wrapPrivateDevice(createWPEPresentDeviceState(adapter, descriptor), descriptor.label, true);
}

WPEPrototypeDeviceState* wpePresentDeviceState(Device& device)
{
    return device.isWPEPresentDevice() ? static_cast<WPEPrivateDevice&>(device).presentState() : nullptr;
}

} // namespace WebCore::WebGPU
