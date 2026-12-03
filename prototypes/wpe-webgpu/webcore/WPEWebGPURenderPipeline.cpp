#include "config.h"
#include "WPEWebGPURenderPipeline.h"

#include "WPEWebGPUDevice.h"
#include <WebCore/WebGPURenderPipelineDescriptor.h>
#include <memory>
#include <wpe_webgpu_pipeline.h>
#include <wtf/Assertions.h>
#include <wtf/text/CString.h>

namespace WebCore::WebGPU {

namespace {

using NativePipeline = std::unique_ptr<wpe_webgpu_render_pipeline, decltype(&wpe_webgpu_render_pipeline_release)>;

bool isDefaultPrimitive(const PrimitiveState& primitive)
{
    return primitive.topology == PrimitiveTopology::TriangleList && !primitive.stripIndexFormat
        && primitive.frontFace == FrontFace::CCW && primitive.cullMode == CullMode::None && !primitive.unclippedDepth;
}

bool isDefaultMultisample(const MultisampleState& multisample)
{
    return multisample.count == 1 && multisample.mask == 0xFFFFFFFF && !multisample.alphaToCoverageEnabled;
}

bool isReplaceBlend(const BlendComponent& component)
{
    return component.operation == BlendOperation::Add && component.srcFactor == BlendFactor::One && component.dstFactor == BlendFactor::Zero;
}

std::optional<uint32_t> resolveFormat(const RenderPipelineDescriptor& descriptor)
{
    if (descriptor.layout || descriptor.depthStencil || !descriptor.vertex.buffers.isEmpty() || !descriptor.fragment)
        return std::nullopt;
    if ((descriptor.primitive && !isDefaultPrimitive(*descriptor.primitive)) || (descriptor.multisample && !isDefaultMultisample(*descriptor.multisample)))
        return std::nullopt;
    auto& targets = descriptor.fragment->targets;
    if (targets.size() != 1 || !targets[0])
        return std::nullopt;
    auto& target = *targets[0];
    if (target.writeMask != ColorWriteFlags_All || (target.blend && (!isReplaceBlend(target.blend->color) || !isReplaceBlend(target.blend->alpha))))
        return std::nullopt;
    switch (target.format) {
    case TextureFormat::Rgba8unorm:
        return WPE_WEBGPU_TEXTURE_FORMAT_RGBA8_UNORM;
    case TextureFormat::Bgra8unorm:
        return WPE_WEBGPU_TEXTURE_FORMAT_BGRA8_UNORM;
    default:
        return std::nullopt;
    }
}

struct NativeStage {
    wpe_webgpu_shader_module* module;
    CString entry;

    const uint8_t* entryBytes() const { return entry.isNull() ? nullptr : byteCast<uint8_t>(entry.span()).data(); }
};

std::optional<NativeStage> resolveStage(WPEPrototypeDeviceState& state, const ProgrammableStage& stage)
{
    if (!stage.constants.isEmpty())
        return std::nullopt;
    WeakPtr<ShaderModule> module = stage.module;
    if (!module)
        return std::nullopt;
    auto* native = state.nativeShader(*module);
    if (!native)
        return std::nullopt;
    // The native API distinguishes omitted entry points from empty names.
    if (stage.entryPoint.isNull())
        return NativeStage { native, { } };
    if (stage.entryPoint.isEmpty())
        return std::nullopt;
    auto entry = stage.entryPoint.tryGetUTF8();
    if (!entry)
        return std::nullopt;
    return NativeStage { native, WTF::move(*entry) };
}

class WPEWebGPURenderPipeline final : public RenderPipeline {
public:
    explicit WPEWebGPURenderPipeline(NativePipeline&& backing)
        : m_backing(WTF::move(backing))
    {
    }

    wpe_webgpu_render_pipeline* native() const { return m_backing.get(); }

private:
    Ref<BindGroupLayout> getBindGroupLayout(uint32_t) final
    {
        // This non-nullable WebCore API has no private-prototype equivalent.
        RELEASE_ASSERT_NOT_REACHED();
    }

    void setLabelInternal(const String&) final { } // WebCore retains the label.

    NativePipeline m_backing;
};

} // anonymous namespace

RefPtr<RenderPipeline> createWPEPrototypeRenderPipeline(WPEPrototypeDeviceState& state, const RenderPipelineDescriptor& descriptor)
{
    auto format = resolveFormat(descriptor);
    if (!state.native() || !format)
        return nullptr;
    auto vertex = resolveStage(state, descriptor.vertex);
    auto fragment = resolveStage(state, *descriptor.fragment);
    if (!vertex || !fragment)
        return nullptr;
    NativePipeline backing(wpe_webgpu_render_pipeline_create(state.native(), vertex->module, vertex->entryBytes(), vertex->entry.length(), fragment->module, fragment->entryBytes(), fragment->entry.length(), *format), wpe_webgpu_render_pipeline_release);
    if (!backing)
        return nullptr;
    auto pipeline = adoptRef(*new WPEWebGPURenderPipeline(WTF::move(backing)));
    pipeline->setLabel(String { descriptor.label });
    return pipeline;
}

wpe_webgpu_render_pipeline* WPEPrototypeDeviceState::nativePipeline(const RenderPipeline& pipeline) const
{
    if (!native() || !m_pipelines.contains(pipeline))
        return nullptr;
    return static_cast<const WPEWebGPURenderPipeline&>(pipeline).native();
}

} // namespace WebCore::WebGPU
