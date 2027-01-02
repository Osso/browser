#include "config.h"
#include "WPEWebGPUCommandEncoder.h"

#include "WPEWebGPURenderRecorder.h"
#include "WPEWebGPUTexture.h"
#include <limits>
#include <utility>

namespace WebCore::WebGPU {

namespace {

using NativeEncoder = std::unique_ptr<wpe_webgpu_command_encoder, decltype(&wpe_webgpu_command_encoder_release)>;
using NativeComputePass = std::unique_ptr<wpe_webgpu_compute_pass, decltype(&wpe_webgpu_compute_pass_release)>;

constexpr auto invalidCopyShape = "an origin or size has the wrong number of values"_s;

// The first failure makes the encoder invalid, and finish() reports it.
class WPEPrototypeCommandEncoder final : public CommandEncoder {
public:
    WPEPrototypeCommandEncoder(WPEPrototypeDeviceState& state, NativeEncoder&& encoder)
        : m_state(state)
        , m_encoder(WTF::move(encoder))
    {
    }

    WPEPrototypeDeviceState& state() const { return m_state.get(); }

    void fail(const String& message)
    {
        if (!m_encoder) {
            m_state->reportValidationError("The command encoder is finished"_s);
            return;
        }
        if (m_failure.isNull())
            m_failure = message;
    }

    void record(bool accepted, ASCIILiteral operation)
    {
        if (!accepted)
            fail(takeWPENativeFailure(operation).message);
    }

    void closePass() { m_passOpen = false; }

private:
    // False when the command must not be recorded.
    bool validateRecording()
    {
        if (m_passOpen)
            fail("The command encoder is locked by an open pass"_s);
        else if (!m_encoder)
            fail({ });
        return m_encoder && m_failure.isNull();
    }

    void copyBufferToBuffer(const Buffer& source, Size64 sourceOffset, const Buffer& destination, Size64 destinationOffset, Size64 size) final
    {
        if (validateRecording())
            record(wpe_webgpu_command_encoder_copy_buffer_to_buffer(m_encoder.get(), m_state->nativeBuffer(source), sourceOffset, m_state->nativeBuffer(destination), destinationOffset, size), "copyBufferToBuffer"_s);
    }

    void copyBufferToTexture(const ImageCopyBuffer& source, const ImageCopyTexture& destination, const Extent3D& size) final
    {
        if (!validateRecording())
            return;
        auto to = nativeTextureCopy(m_state, destination);
        auto extent = nativeExtent(size);
        if (!to || !extent)
            return fail(invalidCopyShape);
        auto layout = nativeBufferLayout(source);
        record(wpe_webgpu_command_encoder_copy_buffer_to_texture(m_encoder.get(), m_state->nativeBuffer(source.buffer.get()), &layout, &*to, &*extent), "copyBufferToTexture"_s);
    }

    void copyTextureToBuffer(const ImageCopyTexture& source, const ImageCopyBuffer& destination, const Extent3D& size) final
    {
        if (!validateRecording())
            return;
        auto from = nativeTextureCopy(m_state, source);
        auto extent = nativeExtent(size);
        if (!from || !extent)
            return fail(invalidCopyShape);
        auto layout = nativeBufferLayout(destination);
        record(wpe_webgpu_command_encoder_copy_texture_to_buffer(m_encoder.get(), &*from, m_state->nativeBuffer(destination.buffer.get()), &layout, &*extent), "copyTextureToBuffer"_s);
    }

    void copyTextureToTexture(const ImageCopyTexture& source, const ImageCopyTexture& destination, const Extent3D& size) final
    {
        if (!validateRecording())
            return;
        auto from = nativeTextureCopy(m_state, source);
        auto to = nativeTextureCopy(m_state, destination);
        auto extent = nativeExtent(size);
        if (!from || !to || !extent)
            return fail(invalidCopyShape);
        record(wpe_webgpu_command_encoder_copy_texture_to_texture(m_encoder.get(), &*from, &*to, &*extent), "copyTextureToTexture"_s);
    }

    void clearBuffer(const Buffer& buffer, Size64 offset, std::optional<Size64> size) final
    {
        if (validateRecording())
            record(wpe_webgpu_command_encoder_clear_buffer(m_encoder.get(), m_state->nativeBuffer(buffer), offset, size.value_or(0), size.has_value()), "clearBuffer"_s);
    }

    void resolveQuerySet(const QuerySet& querySet, Size32 first, Size32 count, const Buffer& destination, Size64 offset) final
    {
        if (validateRecording())
            record(wpe_webgpu_command_encoder_resolve_query_set(m_encoder.get(), m_state->nativeQuerySet(querySet), first, count, m_state->nativeBuffer(destination), offset), "resolveQuerySet"_s);
    }

    void writeTimestamp(const QuerySet&, Size32) final { fail("Timestamp queries are not supported"_s); }

    RefPtr<RenderPassEncoder> beginRenderPass(const RenderPassDescriptor&) final;
    RefPtr<ComputePassEncoder> beginComputePass(const std::optional<ComputePassDescriptor>&) final;
    NativeRenderRecorder beginNativeRenderPass(const RenderPassDescriptor&);

    RefPtr<CommandBuffer> finish(const CommandBufferDescriptor& descriptor) final
    {
        RefPtr<CommandBuffer> commands;
        if (validateRecording()) {
            commands = m_state->adoptCommandBuffer(wpe_webgpu_command_encoder_finish(m_encoder.get()));
            if (!commands)
                m_state->reportNativeFailure("Command encoder finish"_s);
        } else if (m_encoder)
            m_state->reportValidationError(m_failure);
        m_encoder.reset();
        if (!commands)
            commands = m_state->createInvalidCommandBuffer();
        commands->setLabel(String { descriptor.label });
        return commands;
    }

    // Debug labels have no effect on the result, and no tool reads them here.
    void pushDebugGroup(String&&) final { }
    void popDebugGroup() final { }
    void insertDebugMarker(String&&) final { }
    void setLabelInternal(const String&) final { } // WebCore retains the label.

    const Ref<WPEPrototypeDeviceState> m_state;
    NativeEncoder m_encoder;
    String m_failure;
    bool m_passOpen { false };
};

// A pass that is destroyed without end() leaves its encoder locked, so that
// finish() fails.
class WPEPrototypeRenderPass final : public WPEWebGPURenderRecorder<RenderPassEncoder> {
public:
    WPEPrototypeRenderPass(WPEPrototypeCommandEncoder& encoder, NativeRenderRecorder&& recorder, uint64_t maxDrawCount)
        : WPEWebGPURenderRecorder(encoder.state(), WTF::move(recorder))
        , m_encoder(&encoder)
        , m_remainingDraws(maxDrawCount)
    {
    }

private:
    void fail(const String& message) final
    {
        if (RefPtr encoder = m_encoder)
            encoder->fail(message);
        else
            m_state->reportValidationError("The render pass has ended"_s);
    }

    bool countDraw() final
    {
        if (!m_remainingDraws) {
            fail("The render pass exceeded maxDrawCount"_s);
            return false;
        }
        --m_remainingDraws;
        return true;
    }

    void setViewport(float x, float y, float width, float height, float minDepth, float maxDepth) final
    {
        record(wpe_webgpu_render_pass_set_viewport(m_recorder.get(), x, y, width, height, minDepth, maxDepth), "setViewport"_s);
    }

    void setScissorRect(IntegerCoordinate x, IntegerCoordinate y, IntegerCoordinate width, IntegerCoordinate height) final
    {
        record(wpe_webgpu_render_pass_set_scissor(m_recorder.get(), x, y, width, height), "setScissorRect"_s);
    }

    void setBlendConstant(Color color) final;

    void setStencilReference(StencilValue reference) final
    {
        record(wpe_webgpu_render_pass_set_stencil_reference(m_recorder.get(), reference), "setStencilReference"_s);
    }

    void beginOcclusionQuery(Size32 index) final
    {
        record(wpe_webgpu_render_pass_begin_occlusion_query(m_recorder.get(), index), "beginOcclusionQuery"_s);
    }

    void endOcclusionQuery() final
    {
        record(wpe_webgpu_render_pass_end_occlusion_query(m_recorder.get()), "endOcclusionQuery"_s);
    }

    void executeBundles(Vector<Ref<RenderBundle>>&& bundles) final
    {
        auto native = bundles.map([&](auto& bundle) -> const wpe_webgpu_render_bundle* { return m_state->nativeBundle(bundle.get()); });
        record(wpe_webgpu_render_pass_execute_bundles(m_recorder.get(), native.span().data(), native.size()), "executeBundles"_s);
    }

    void end() final
    {
        if (!m_encoder)
            return fail({ });
        record(wpe_webgpu_render_pass_end(m_recorder.get()), "Render pass end"_s);
        m_recorder.reset();
        std::exchange(m_encoder, nullptr)->closePass();
    }

    RefPtr<WPEPrototypeCommandEncoder> m_encoder;
    uint64_t m_remainingDraws;
};

class WPEPrototypeComputePass final : public ComputePassEncoder {
public:
    WPEPrototypeComputePass(WPEPrototypeCommandEncoder& encoder, NativeComputePass&& pass)
        : m_state(encoder.state())
        , m_encoder(&encoder)
        , m_pass(WTF::move(pass))
    {
    }

private:
    void fail(const String& message)
    {
        if (RefPtr encoder = m_encoder)
            encoder->fail(message);
        else
            m_state->reportValidationError("The compute pass has ended"_s);
    }

    void record(bool accepted, ASCIILiteral operation)
    {
        if (!accepted)
            fail(takeWPENativeFailure(operation).message);
    }

    void setPipeline(const ComputePipeline& pipeline) final
    {
        record(wpe_webgpu_compute_pass_set_pipeline(m_pass.get(), m_state->nativePipeline(pipeline)), "setPipeline"_s);
    }

    void dispatch(Size32 x, Size32 y, Size32 z) final
    {
        record(wpe_webgpu_compute_pass_dispatch(m_pass.get(), x, y, z), "dispatchWorkgroups"_s);
    }

    void dispatchIndirect(const Buffer& buffer, Size64 offset) final
    {
        record(wpe_webgpu_compute_pass_dispatch_indirect(m_pass.get(), m_state->nativeBuffer(buffer), offset), "dispatchWorkgroupsIndirect"_s);
    }

    void setBindGroup(Index32 index, const BindGroup* group, std::optional<Vector<BufferDynamicOffset>>&& offsets) final
    {
        recordBindGroup(index, group, offsets ? offsets->span() : std::span<const uint32_t> { });
    }

    void setBindGroup(Index32 index, const BindGroup* group, std::span<const uint32_t> offsets, Size64 start, Size32 length) final
    {
        if (start > offsets.size() || length > offsets.size() - start)
            return fail("setBindGroup failed: the dynamic offsets are out of bounds"_s);
        recordBindGroup(index, group, offsets.subspan(static_cast<size_t>(start), length));
    }

    void recordBindGroup(Index32 index, const BindGroup* group, std::span<const uint32_t> offsets)
    {
        auto* native = group ? m_state->nativeBindGroup(*group) : nullptr;
        if (group && !native)
            return fail("setBindGroup failed: the bind group is invalid or belongs to another device"_s);
        record(wpe_webgpu_compute_pass_set_bind_group(m_pass.get(), index, native, offsets.data(), offsets.size()), "setBindGroup"_s);
    }

    void end() final
    {
        if (!m_encoder)
            return fail({ });
        record(wpe_webgpu_compute_pass_end(m_pass.get()), "Compute pass end"_s);
        m_pass.reset();
        std::exchange(m_encoder, nullptr)->closePass();
    }

    // Debug labels have no effect on the result, and no tool reads them here.
    void pushDebugGroup(String&&) final { }
    void popDebugGroup() final { }
    void insertDebugMarker(String&&) final { }
    void setLabelInternal(const String&) final { } // WebCore retains the label.

    const Ref<WPEPrototypeDeviceState> m_state;
    RefPtr<WPEPrototypeCommandEncoder> m_encoder;
    NativeComputePass m_pass;
};

std::optional<ColorDict> resolveColor(const Color& color)
{
    return WTF::switchOn(color, [](const Vector<double>& values) -> std::optional<ColorDict> {
        if (values.size() != 4)
            return std::nullopt;
        return ColorDict { values[0], values[1], values[2], values[3] };
    }, [](const ColorDict& value) -> std::optional<ColorDict> {
        return value;
    });
}

void WPEPrototypeRenderPass::setBlendConstant(Color color)
{
    auto resolved = resolveColor(color);
    if (!resolved)
        return fail("setBlendConstant failed: a color needs four numbers"_s);
    record(wpe_webgpu_render_pass_set_blend_constant(m_recorder.get(), resolved->r, resolved->g, resolved->b, resolved->a), "setBlendConstant"_s);
}

// Accepts the attachment structs, which hold either a view or a texture.
template<typename Attachment>
wpe_webgpu_texture_view* attachmentView(const WPEPrototypeDeviceState& state, const Attachment& attachment)
{
    if (RefPtr view = attachment.textureView())
        return state.nativeView(*view);
    RefPtr texture = attachment.texture();
    return texture ? state.nativeView(*texture) : nullptr;
}

wpe_webgpu_texture_view* resolveTargetView(const WPEPrototypeDeviceState& state, const RenderPassColorAttachment& attachment)
{
    if (RefPtr view = attachment.resolveTextureView())
        return state.nativeView(*view);
    RefPtr texture = attachment.resolveTexture();
    return texture ? state.nativeView(*texture) : nullptr;
}

std::optional<wpe_webgpu_color_attachment> nativeColorAttachment(const WPEPrototypeDeviceState& state, const std::optional<RenderPassColorAttachment>& attachment)
{
    if (!attachment)
        return wpe_webgpu_color_attachment { };
    auto* view = attachmentView(state, *attachment);
    auto* resolveTarget = resolveTargetView(state, *attachment);
    auto clear = resolveColor(attachment->clearValue.value_or(ColorDict { }));
    if (!view || (attachment->resolveTarget && !resolveTarget) || !clear)
        return std::nullopt;
    return wpe_webgpu_color_attachment {
        .view = view,
        .depth_slice = wpeNative(attachment->depthSlice),
        .resolve_target = resolveTarget,
        .load_op = wpeNative(attachment->loadOp),
        .store_op = wpeNative(attachment->storeOp),
        .clear = { clear->r, clear->g, clear->b, clear->a },
    };
}

std::optional<wpe_webgpu_depth_stencil_attachment> nativeDepthAttachment(const WPEPrototypeDeviceState& state, const RenderPassDepthStencilAttachment& attachment)
{
    auto* view = attachmentView(state, attachment);
    if (!view)
        return std::nullopt;
    return wpe_webgpu_depth_stencil_attachment {
        .view = view,
        .depth_load_op = wpeNative(attachment.depthLoadOp),
        .depth_store_op = wpeNative(attachment.depthStoreOp),
        .depth_clear = attachment.depthClearValue,
        .stencil_load_op = wpeNative(attachment.stencilLoadOp),
        .stencil_store_op = wpeNative(attachment.stencilStoreOp),
        .stencil_clear = attachment.stencilClearValue,
    };
}

NativeRenderRecorder WPEPrototypeCommandEncoder::beginNativeRenderPass(const RenderPassDescriptor& descriptor)
{
    NativeRenderRecorder none(nullptr, wpe_webgpu_render_recorder_release);
    if (descriptor.timestampWrites) {
        fail("Timestamp queries are not supported"_s);
        return none;
    }
    Vector<wpe_webgpu_color_attachment> colors;
    for (auto& attachment : descriptor.colorAttachments) {
        auto color = nativeColorAttachment(m_state, attachment);
        if (!color) {
            fail("beginRenderPass failed: a color view, resolve target or clear color is invalid"_s);
            return none;
        }
        colors.append(*color);
    }
    std::optional<wpe_webgpu_depth_stencil_attachment> depthStencil;
    if (descriptor.depthStencilAttachment) {
        depthStencil = nativeDepthAttachment(m_state, *descriptor.depthStencilAttachment);
        if (!depthStencil) {
            fail("beginRenderPass failed: the depth view is invalid or belongs to another device"_s);
            return none;
        }
    }
    RefPtr querySet = descriptor.occlusionQuerySet.get();
    auto* occlusionQueries = querySet ? m_state->nativeQuerySet(*querySet) : nullptr;
    if (querySet && !occlusionQueries) {
        fail("beginRenderPass failed: the occlusion query set is invalid or belongs to another device"_s);
        return none;
    }
    wpe_webgpu_render_pass_descriptor resolved {
        .colors = colors.span().data(),
        .color_count = colors.size(),
        .depth_stencil = depthStencil ? &*depthStencil : nullptr,
        .occlusion_queries = occlusionQueries,
    };
    NativeRenderRecorder recorder(wpe_webgpu_render_pass_begin(m_encoder.get(), &resolved), wpe_webgpu_render_recorder_release);
    record(!!recorder, "beginRenderPass"_s);
    return recorder;
}

RefPtr<RenderPassEncoder> WPEPrototypeCommandEncoder::beginRenderPass(const RenderPassDescriptor& descriptor)
{
    NativeRenderRecorder recorder(nullptr, wpe_webgpu_render_recorder_release);
    if (validateRecording())
        recorder = beginNativeRenderPass(descriptor);
    m_passOpen = true;
    // WebCore's public descriptor supplies its default limit. An omitted internal limit is unbounded.
    auto pass = adoptRef(*new WPEPrototypeRenderPass(*this, WTF::move(recorder), descriptor.maxDrawCount.value_or(std::numeric_limits<uint64_t>::max())));
    pass->setLabel(String { descriptor.label });
    return pass;
}

RefPtr<ComputePassEncoder> WPEPrototypeCommandEncoder::beginComputePass(const std::optional<ComputePassDescriptor>& descriptor)
{
    NativeComputePass nativePass(nullptr, wpe_webgpu_compute_pass_release);
    if (descriptor && descriptor->timestampWrites)
        fail("Timestamp queries are not supported"_s);
    if (validateRecording()) {
        nativePass.reset(wpe_webgpu_compute_pass_begin(m_encoder.get()));
        record(!!nativePass, "beginComputePass"_s);
    }
    m_passOpen = true;
    auto pass = adoptRef(*new WPEPrototypeComputePass(*this, WTF::move(nativePass)));
    if (descriptor)
        pass->setLabel(String { descriptor->label });
    return pass;
}

} // anonymous namespace

RefPtr<CommandEncoder> createWPEPrototypeCommandEncoder(WPEPrototypeDeviceState& state)
{
    NativeEncoder encoder(wpe_webgpu_command_encoder_create(state.native()), wpe_webgpu_command_encoder_release);
    if (!encoder) {
        state.reportNativeFailure("Command encoder creation"_s);
        return nullptr;
    }
    return adoptRef(*new WPEPrototypeCommandEncoder(state, WTF::move(encoder)));
}

} // namespace WebCore::WebGPU
