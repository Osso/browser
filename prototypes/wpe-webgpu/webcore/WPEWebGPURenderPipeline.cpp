#include "config.h"
#include "WPEWebGPURenderPipeline.h"

#include "WPEWebGPUDevice.h"
#include "WPEWebGPUBindingLayoutEntries.h"
#include <WebCore/WebGPUBindGroupLayoutDescriptor.h>
#include <WebCore/WebGPUPipelineLayoutDescriptor.h>
#include <WebCore/WebGPURenderPipelineDescriptor.h>
#include <memory>
#include <wpe_webgpu_pipeline.h>
#include <wtf/text/CString.h>

namespace WebCore::WebGPU {

namespace {

using NativePipeline = std::unique_ptr<wpe_webgpu_render_pipeline, decltype(&wpe_webgpu_render_pipeline_release)>;
using NativeBindGroupLayout = std::unique_ptr<wpe_webgpu_bind_group_layout, decltype(&wpe_webgpu_bind_group_layout_release)>;
using NativePipelineLayout = std::unique_ptr<wpe_webgpu_pipeline_layout, decltype(&wpe_webgpu_pipeline_layout_release)>;

class WPEWebGPUBindGroupLayout final : public BindGroupLayout {
public:
    explicit WPEWebGPUBindGroupLayout(wpe_webgpu_bind_group_layout* backing)
        : m_backing(backing, wpe_webgpu_bind_group_layout_release)
    {
    }

    wpe_webgpu_bind_group_layout* native() const { return m_backing.get(); }

private:
    void setLabelInternal(const String&) final { } // WebCore retains the label.

    NativeBindGroupLayout m_backing;
};

class WPEWebGPUPipelineLayout final : public PipelineLayout {
public:
    explicit WPEWebGPUPipelineLayout(NativePipelineLayout&& backing)
        : m_backing(WTF::move(backing))
    {
    }

    const wpe_webgpu_pipeline_layout* native() const { return m_backing.get(); }

private:
    void setLabelInternal(const String&) final { } // WebCore retains the label.

    // Only automatic layouts have a null backing.
    NativePipelineLayout m_backing;
};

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
    if (descriptor.depthStencil || !descriptor.vertex.buffers.isEmpty() || !descriptor.fragment)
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
    case TextureFormat::Rgba8unormSRGB:
        return WPE_WEBGPU_TEXTURE_FORMAT_RGBA8_UNORM_SRGB;
    case TextureFormat::Bgra8unormSRGB:
        return WPE_WEBGPU_TEXTURE_FORMAT_BGRA8_UNORM_SRGB;
    case TextureFormat::Rgba16float:
        return WPE_WEBGPU_TEXTURE_FORMAT_RGBA16_FLOAT;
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

} // anonymous namespace

class WPEWebGPURenderPipeline final : public RenderPipeline {
public:
    WPEWebGPURenderPipeline(WPEPrototypeDeviceState& owner, NativePipeline&& backing)
        : m_owner(owner)
        , m_backing(WTF::move(backing))
    {
    }

    wpe_webgpu_render_pipeline* native() const { return m_backing.get(); }

private:
    Ref<BindGroupLayout> getBindGroupLayout(uint32_t index) final
    {
        auto* backing = m_owner->native() ? wpe_webgpu_render_pipeline_get_bind_group_layout(m_owner->native(), native(), index) : nullptr;
        if (!backing)
            m_owner->reportValidationError("Invalid WPE WebGPU pipeline bind group layout index or lost device"_s);
        return m_owner->adoptBindGroupLayout(backing);
    }

    void setLabelInternal(const String&) final { } // WebCore retains the label.

    Ref<WPEPrototypeDeviceState> m_owner;
    NativePipeline m_backing;
};

RefPtr<RenderPipeline> createWPEPrototypeRenderPipeline(WPEPrototypeDeviceState& state, const RenderPipelineDescriptor& descriptor)
{
    auto format = resolveFormat(descriptor);
    if (!state.native() || !format)
        return nullptr;
    auto layout = state.resolvePipelineLayout(descriptor.layout);
    if (!layout)
        return nullptr;
    auto vertex = resolveStage(state, descriptor.vertex);
    auto fragment = resolveStage(state, *descriptor.fragment);
    if (!vertex || !fragment)
        return nullptr;
    NativePipeline backing(wpe_webgpu_render_pipeline_create(state.native(), vertex->module, vertex->entryBytes(), vertex->entry.length(), fragment->module, fragment->entryBytes(), fragment->entry.length(), *format, *layout), wpe_webgpu_render_pipeline_release);
    if (!backing)
        return nullptr;
    auto pipeline = adoptRef(*new WPEWebGPURenderPipeline(state, WTF::move(backing)));
    pipeline->setLabel(String { descriptor.label });
    return pipeline;
}

wpe_webgpu_render_pipeline* WPEPrototypeDeviceState::nativePipeline(const RenderPipeline& pipeline) const
{
    if (!native() || !m_pipelines.contains(pipeline))
        return nullptr;
    return static_cast<const WPEWebGPURenderPipeline&>(pipeline).native();
}

Ref<BindGroupLayout> WPEPrototypeDeviceState::adoptBindGroupLayout(wpe_webgpu_bind_group_layout* backing)
{
    auto layout = adoptRef(*new WPEWebGPUBindGroupLayout(backing));
    // Invalid query results must never enter the set of usable layouts.
    if (backing)
        m_bindGroupLayouts.add(layout.get());
    return layout;
}

RefPtr<BindGroupLayout> WPEPrototypeDeviceState::createBindGroupLayout(const BindGroupLayoutDescriptor& descriptor)
{
    auto entries = convertWPEPrototypeBindGroupLayoutEntries(descriptor);
    if (!native() || !entries) {
        reportValidationError("Invalid WPE WebGPU bind group layout descriptor or lost device"_s);
        return nullptr;
    }
    bool descriptorRejected = false;
    auto* backing = wpe_webgpu_bind_group_layout_create(native(), entries->span().data(), entries->size(), &descriptorRejected);
    if (!backing) {
        if (descriptorRejected)
            reportValidationError("Native WPE WebGPU bind group layout descriptor was rejected"_s);
        else
            reportInternalError("Native WPE WebGPU bind group layout creation failed"_s);
        return nullptr;
    }
    auto layout = adoptBindGroupLayout(backing);
    layout->setLabel(String { descriptor.label });
    return layout;
}

bool WPEPrototypeDeviceState::isValidBindGroupLayout(const BindGroupLayout& layout) const
{
    return !!nativeLayout(layout);
}

wpe_webgpu_bind_group_layout* WPEPrototypeDeviceState::nativeLayout(const BindGroupLayout& layout) const
{
    if (!native() || !m_bindGroupLayouts.contains(layout))
        return nullptr;
    auto* backing = static_cast<const WPEWebGPUBindGroupLayout&>(layout).native();
    return wpe_webgpu_bind_group_layout_is_valid(native(), backing) ? backing : nullptr;
}

RefPtr<PipelineLayout> WPEPrototypeDeviceState::createPipelineLayout(const PipelineLayoutDescriptor& descriptor)
{
    if (!native()) {
        reportValidationError("Cannot create WPE WebGPU pipeline layout on a lost device"_s);
        return nullptr;
    }

    NativePipelineLayout backing(nullptr, wpe_webgpu_pipeline_layout_release);
    if (descriptor.bindGroupLayouts) {
        Vector<const wpe_webgpu_bind_group_layout*> groups;
        for (auto& group : *descriptor.bindGroupLayouts) {
            auto* nativeGroup = nativeLayout(group.get());
            if (!nativeGroup) {
                reportValidationError("Invalid WPE WebGPU pipeline bind group layout"_s);
                return nullptr;
            }
            groups.append(nativeGroup);
        }
        backing.reset(wpe_webgpu_pipeline_layout_create(native(), groups.span().data(), groups.size()));
        if (!backing) {
            reportInternalError("Native WPE WebGPU pipeline layout creation failed"_s);
            return nullptr;
        }
    }

    auto layout = adoptRef(*new WPEWebGPUPipelineLayout(WTF::move(backing)));
    layout->setLabel(String { descriptor.label });
    m_pipelineLayouts.add(layout.get());
    return layout;
}

std::optional<const wpe_webgpu_pipeline_layout*> WPEPrototypeDeviceState::resolvePipelineLayout(const WeakPtr<PipelineLayout>& layout) const
{
    if (!native())
        return std::nullopt;
    // An unassigned WeakPtr has no implementation; an expired one still does.
    if (layout.isHashTableEmptyValue())
        return nullptr;
    if (!layout || !m_pipelineLayouts.contains(*layout))
        return std::nullopt;
    return static_cast<const WPEWebGPUPipelineLayout&>(*layout).native();
}

} // namespace WebCore::WebGPU
