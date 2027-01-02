#include "config.h"

#include "WPEWebGPUBindingLayoutEntries.h"
#include "WPEWebGPUDevice.h"
#include <WebCore/WebGPUBindGroupLayoutDescriptor.h>
#include <WebCore/WebGPUComputePipelineDescriptor.h>
#include <WebCore/WebGPUPipelineLayoutDescriptor.h>
#include <WebCore/WebGPURenderPipelineDescriptor.h>
#include <wtf/text/CString.h>

namespace WebCore::WebGPU {

namespace {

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

template<typename Pipeline, typename Native, void (*release)(Native*), wpe_webgpu_bind_group_layout* (*getLayout)(const wpe_webgpu_device*, const Native*, uint32_t)>
class WPEWebGPUPipeline final : public Pipeline {
public:
    WPEWebGPUPipeline(WPEPrototypeDeviceState& owner, Native* backing)
        : m_owner(owner)
        , m_backing(backing, release)
    {
    }

    Native* native() const { return m_backing.get(); }

private:
    Ref<BindGroupLayout> getBindGroupLayout(uint32_t index) final
    {
        auto* backing = getLayout(m_owner->native(), native(), index);
        if (!backing)
            m_owner->reportNativeFailure("Pipeline bind group layout query"_s);
        return m_owner->adoptBindGroupLayout(backing);
    }

    void setLabelInternal(const String&) final { } // WebCore retains the label.

    const Ref<WPEPrototypeDeviceState> m_owner;
    const std::unique_ptr<Native, void (*)(Native*)> m_backing;
};

using WPEWebGPURenderPipeline = WPEWebGPUPipeline<RenderPipeline, wpe_webgpu_render_pipeline, wpe_webgpu_render_pipeline_release, wpe_webgpu_render_pipeline_get_bind_group_layout>;
using WPEWebGPUComputePipeline = WPEWebGPUPipeline<ComputePipeline, wpe_webgpu_compute_pipeline, wpe_webgpu_compute_pipeline_release, wpe_webgpu_compute_pipeline_get_bind_group_layout>;

wpe_webgpu_text nativeText(const CString& text)
{
    return { byteCast<uint8_t>(text.span()).data(), text.length() };
}

// Owns the text that the native stage borrows.
class NativeStage {
    WTF_MAKE_NONCOPYABLE(NativeStage);
public:
    NativeStage(const WPEPrototypeDeviceState& state, const ProgrammableStage& stage)
        : m_entryPoint(stage.entryPoint.utf8())
        , m_names(stage.constants.map([](auto& constant) { return constant.key.utf8(); }))
    {
        for (size_t index = 0; index < m_names.size(); ++index)
            m_constants.append({ nativeText(m_names[index]), stage.constants[index].value });
        WeakPtr<ShaderModule> module = stage.module;
        m_native = {
            .module = module ? state.nativeShader(*module) : nullptr,
            .entry_point = stage.entryPoint.isNull() ? wpe_webgpu_text { nullptr, 0 } : nativeText(m_entryPoint),
            .constants = m_constants.span().data(),
            .constant_count = m_constants.size(),
        };
    }

    const wpe_webgpu_stage& native() const { return m_native; }

private:
    CString m_entryPoint;
    Vector<CString> m_names;
    Vector<wpe_webgpu_constant> m_constants;
    wpe_webgpu_stage m_native;
};

// Owns the attributes that the native layouts borrow.
class NativeVertexBuffers {
    WTF_MAKE_NONCOPYABLE(NativeVertexBuffers);
public:
    explicit NativeVertexBuffers(const Vector<std::optional<VertexBufferLayout>>& buffers)
    {
        for (auto& buffer : buffers)
            m_attributes.append(convertAttributes(buffer));
        for (size_t slot = 0; slot < buffers.size(); ++slot) {
            auto& buffer = buffers[slot];
            m_native.append({
                .array_stride = buffer ? buffer->arrayStride : 0,
                .step_mode = buffer ? wpeNative(buffer->stepMode) : WPE_WEBGPU_ABSENT,
                .attributes = m_attributes[slot].span().data(),
                .attribute_count = m_attributes[slot].size(),
            });
        }
    }

    const Vector<wpe_webgpu_vertex_buffer>& native() const { return m_native; }

private:
    static Vector<wpe_webgpu_vertex_attribute> convertAttributes(const std::optional<VertexBufferLayout>& buffer)
    {
        if (!buffer)
            return { };
        return buffer->attributes.map([](auto& attribute) {
            return wpe_webgpu_vertex_attribute { wpeNative(attribute.format), attribute.offset, attribute.shaderLocation };
        });
    }

    Vector<Vector<wpe_webgpu_vertex_attribute>> m_attributes;
    Vector<wpe_webgpu_vertex_buffer> m_native;
};

wpe_webgpu_blend_component nativeBlend(const BlendComponent& component)
{
    return { wpeNative(component.srcFactor), wpeNative(component.dstFactor), wpeNative(component.operation) };
}

wpe_webgpu_color_target nativeTarget(const std::optional<ColorTargetState>& target)
{
    wpe_webgpu_color_target native { };
    native.format = WPE_WEBGPU_ABSENT;
    if (!target)
        return native;
    native.format = wpeNative(target->format);
    native.write_mask = target->writeMask;
    if (target->blend) {
        native.has_blend = true;
        native.color = nativeBlend(target->blend->color);
        native.alpha = nativeBlend(target->blend->alpha);
    }
    return native;
}

wpe_webgpu_stencil_face nativeStencilFace(const StencilFaceState& face)
{
    return { wpeNative(face.compare), wpeNative(face.failOp), wpeNative(face.depthFailOp), wpeNative(face.passOp) };
}

wpe_webgpu_depth_stencil nativeDepthStencil(const DepthStencilState& state)
{
    return {
        .format = wpeNative(state.format),
        .depth_write_enabled = wpeNative(state.depthWriteEnabled),
        .depth_compare = wpeNative(state.depthCompare),
        .front = nativeStencilFace(state.stencilFront),
        .back = nativeStencilFace(state.stencilBack),
        .read_mask = state.stencilReadMask.value_or(0xFFFFFFFF),
        .write_mask = state.stencilWriteMask.value_or(0xFFFFFFFF),
        .bias = state.depthBias,
        .bias_slope_scale = state.depthBiasSlopeScale,
        .bias_clamp = state.depthBiasClamp,
    };
}

WPENativeFailure invalidPipelineLayout()
{
    return { WPENativeFailure::Kind::Validation, "Pipeline creation failed: the layout is invalid or belongs to another device"_s };
}

} // anonymous namespace

WPEResult<RenderPipeline> WPEPrototypeDeviceState::createRenderPipeline(const RenderPipelineDescriptor& descriptor)
{
    auto layout = resolvePipelineLayout(descriptor.layout);
    if (!layout)
        return makeUnexpected(invalidPipelineLayout());

    NativeStage vertex(*this, descriptor.vertex);
    NativeVertexBuffers buffers(descriptor.vertex.buffers);
    std::optional<NativeStage> fragment;
    Vector<wpe_webgpu_color_target> targets;
    if (descriptor.fragment) {
        fragment.emplace(*this, *descriptor.fragment);
        targets = descriptor.fragment->targets.map(nativeTarget);
    }
    std::optional<wpe_webgpu_depth_stencil> depthStencil;
    if (descriptor.depthStencil)
        depthStencil = nativeDepthStencil(*descriptor.depthStencil);
    auto primitive = descriptor.primitive.value_or(PrimitiveState { });
    auto multisample = descriptor.multisample.value_or(MultisampleState { });
    wpe_webgpu_render_pipeline_descriptor resolved {
        .layout = *layout,
        .vertex = vertex.native(),
        .buffers = buffers.native().span().data(),
        .buffer_count = buffers.native().size(),
        .fragment = fragment ? &fragment->native() : nullptr,
        .targets = targets.span().data(),
        .target_count = targets.size(),
        .topology = wpeNative(primitive.topology),
        .strip_index_format = wpeNative(primitive.stripIndexFormat),
        .front_face = wpeNative(primitive.frontFace),
        .cull_mode = wpeNative(primitive.cullMode),
        .unclipped_depth = primitive.unclippedDepth,
        .depth_stencil = depthStencil ? &*depthStencil : nullptr,
        .sample_count = multisample.count,
        .sample_mask = multisample.mask,
        .alpha_to_coverage = multisample.alphaToCoverageEnabled,
    };
    auto* backing = wpe_webgpu_render_pipeline_create(native(), &resolved);
    if (!backing)
        return makeUnexpected(takeWPENativeFailure("Render pipeline creation"_s));
    auto pipeline = adoptRef(*new WPEWebGPURenderPipeline(*this, backing));
    pipeline->setLabel(String { descriptor.label });
    m_pipelines.add(pipeline.get());
    return Ref<RenderPipeline> { WTF::move(pipeline) };
}

WPEResult<ComputePipeline> WPEPrototypeDeviceState::createComputePipeline(const ComputePipelineDescriptor& descriptor)
{
    auto layout = resolvePipelineLayout(descriptor.layout);
    if (!layout)
        return makeUnexpected(invalidPipelineLayout());
    NativeStage compute(*this, descriptor.compute);
    auto* backing = wpe_webgpu_compute_pipeline_create(native(), *layout, &compute.native());
    if (!backing)
        return makeUnexpected(takeWPENativeFailure("Compute pipeline creation"_s));
    auto pipeline = adoptRef(*new WPEWebGPUComputePipeline(*this, backing));
    pipeline->setLabel(String { descriptor.label });
    m_computePipelines.add(pipeline.get());
    return Ref<ComputePipeline> { WTF::move(pipeline) };
}

wpe_webgpu_render_pipeline* WPEPrototypeDeviceState::nativePipeline(const RenderPipeline& pipeline) const
{
    if (!native() || !m_pipelines.contains(pipeline))
        return nullptr;
    return static_cast<const WPEWebGPURenderPipeline&>(pipeline).native();
}

wpe_webgpu_compute_pipeline* WPEPrototypeDeviceState::nativePipeline(const ComputePipeline& pipeline) const
{
    if (!native() || !m_computePipelines.contains(pipeline))
        return nullptr;
    return static_cast<const WPEWebGPUComputePipeline&>(pipeline).native();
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
        reportValidationError("Bind group layout creation failed: an entry does not have exactly one supported binding type, or the device is lost"_s);
        return nullptr;
    }
    auto* backing = wpe_webgpu_bind_group_layout_create(native(), entries->span().data(), entries->size());
    if (!backing) {
        reportNativeFailure("Bind group layout creation"_s);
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
            reportNativeFailure("Pipeline layout creation"_s);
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
