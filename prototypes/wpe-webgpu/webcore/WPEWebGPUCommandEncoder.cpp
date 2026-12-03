#include "config.h"
#include "WPEWebGPUCommandEncoder.h"

#include "WPEWebGPUDevice.h"
#include "WPEWebGPUTexture.h"
#include <WebCore/WebGPUBindGroup.h>
#include <WebCore/WebGPURenderPipeline.h>
#include <cmath>
#include <limits>
#include <memory>
#include <utility>
#include <wpe_webgpu_command.h>
#include <wpe_webgpu_pass.h>

namespace WebCore::WebGPU {

namespace {

using NativeEncoder = std::unique_ptr<wpe_webgpu_command_encoder, decltype(&wpe_webgpu_command_encoder_release)>;

using NativePass = std::unique_ptr<wpe_webgpu_render_pass, decltype(&wpe_webgpu_pass_release)>;

static std::optional<ColorDict> resolveClearColor(const std::optional<Color>& color)
{
    if (!color)
        return ColorDict { };
    auto channels = WTF::switchOn(*color, [](const Vector<double>& values) -> std::optional<ColorDict> {
        if (values.size() != 4)
            return std::nullopt;
        return ColorDict { values[0], values[1], values[2], values[3] };
    }, [](const ColorDict& value) -> std::optional<ColorDict> {
        return value;
    });
    if (!channels || !std::isfinite(channels->r) || !std::isfinite(channels->g) || !std::isfinite(channels->b) || !std::isfinite(channels->a))
        return std::nullopt;
    return channels;
}

static bool supportsRenderPass(const RenderPassDescriptor& descriptor)
{
    if (descriptor.colorAttachments.size() != 1 || !descriptor.colorAttachments[0]
        || descriptor.depthStencilAttachment || descriptor.occlusionQuerySet || descriptor.timestampWrites)
        return false;
    const auto& attachment = *descriptor.colorAttachments[0];
    return !attachment.depthSlice && !attachment.resolveTarget
        && (attachment.loadOp == LoadOp::Clear || attachment.loadOp == LoadOp::Load)
        && attachment.storeOp == StoreOp::Store;
}

class WPEPrototypeRenderPass;

class WPEPrototypeInvalidComputePass final : public ComputePassEncoder {
public:
    explicit WPEPrototypeInvalidComputePass(WPEPrototypeDeviceState& state)
        : m_state(state)
    {
    }

private:
    void rejectOperation()
    {
        Ref state = m_state;
        state->reportValidationError("WPE WebGPU compute pass is invalid"_s);
    }

    void setPipeline(const ComputePipeline&) final { rejectOperation(); }
    void dispatch(Size32, Size32, Size32) final { rejectOperation(); }
    void dispatchIndirect(const Buffer&, Size64) final { rejectOperation(); }
    void end() final { rejectOperation(); }
    void setBindGroup(Index32, const BindGroup*, std::optional<Vector<BufferDynamicOffset>>&&) final { rejectOperation(); }
    void setBindGroup(Index32, const BindGroup*, std::span<const uint32_t>, Size64, Size32) final { rejectOperation(); }
    void pushDebugGroup(String&&) final { rejectOperation(); }
    void popDebugGroup() final { rejectOperation(); }
    void insertDebugMarker(String&&) final { rejectOperation(); }
    void setLabelInternal(const String&) final { }

    const Ref<WPEPrototypeDeviceState> m_state;
};

class WPEPrototypeCommandEncoder final : public CommandEncoder {
public:
    WPEPrototypeCommandEncoder(WPEPrototypeDeviceState& state, NativeEncoder&& encoder)
        : m_state(state)
        , m_encoder(WTF::move(encoder))
    {
    }

private:
    friend class WPEPrototypeRenderPass;

    void invalidate(const String& message)
    {
        m_encoder.reset();
        m_state->reportValidationError(message);
    }

    bool validatePassRecording()
    {
        if (m_encoder && m_state->native())
            return true;
        invalidate("WPE WebGPU command encoder is invalid, finished, or its device is lost"_s);
        return false;
    }

    bool validateRecording()
    {
        if (!m_renderPassOpen)
            return validatePassRecording();
        invalidate("WPE WebGPU command encoder is locked by an open render pass"_s);
        return false;
    }

    void abandonRenderPass()
    {
        m_renderPassOpen = false;
        m_encoder.reset();
    }

    void completeRenderPass(NativePass pass)
    {
        m_renderPassOpen = false;
        if (!validateRecording())
            return;
        if (!pass || !wpe_webgpu_pass_end(pass.get(), m_encoder.get()))
            invalidate("Native WPE WebGPU render pass was rejected"_s);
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

    Ref<CommandBuffer> invalidCommandBuffer(const CommandBufferDescriptor& descriptor)
    {
        auto commandBuffer = m_state->createInvalidCommandBuffer();
        commandBuffer->setLabel(String { descriptor.label });
        return commandBuffer;
    }

    RefPtr<CommandBuffer> finish(const CommandBufferDescriptor& descriptor) final
    {
        if (!validateRecording())
            return invalidCommandBuffer(descriptor);
        auto* native = wpe_webgpu_command_encoder_finish(m_encoder.get());
        m_encoder.reset();
        if (!native) {
            m_state->reportValidationError("Native WPE WebGPU command encoder finish failed"_s);
            return invalidCommandBuffer(descriptor);
        }
        auto commandBuffer = m_state->adoptCommandBuffer(native);
        if (!commandBuffer)
            return invalidCommandBuffer(descriptor);
        commandBuffer->setLabel(String { descriptor.label });
        return commandBuffer;
    }

    RefPtr<RenderPassEncoder> beginRenderPass(const RenderPassDescriptor&) final;

    RefPtr<ComputePassEncoder> beginComputePass(const std::optional<ComputePassDescriptor>& descriptor) final
    {
        invalidate("WPE WebGPU compute passes are not supported"_s);
        auto pass = adoptRef(*new WPEPrototypeInvalidComputePass(m_state));
        if (descriptor)
            pass->setLabel(String { descriptor->label });
        return pass;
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

    void copyTextureToTexture(const ImageCopyTexture& source, const ImageCopyTexture& destination, const Extent3D& size) final
    {
        if (!validateRecording())
            return;
        auto from = resolveWPEPrototypeTextureRegion(source, size);
        auto to = resolveWPEPrototypeTextureRegion(destination, size);
        if (!from || !to || !wpe_webgpu_command_encoder_copy_texture_to_texture(m_encoder.get(), m_state->nativeTexture(source.texture.get()), m_state->nativeTexture(destination.texture.get()), from->x, from->y, to->x, to->y, from->width, from->height))
            invalidate("Invalid WPE WebGPU 2D texture-to-texture copy"_s);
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
    bool m_renderPassOpen { false };
};

class WPEPrototypeRenderPass final : public RenderPassEncoder {
public:
    explicit WPEPrototypeRenderPass(WPEPrototypeDeviceState& state)
        : m_state(state)
    {
    }

    WPEPrototypeRenderPass(WPEPrototypeCommandEncoder& encoder, NativePass&& pass, uint64_t maxDrawCount)
        : m_state(encoder.m_state)
        , m_encoder(&encoder)
        , m_pass(WTF::move(pass))
        , m_remainingDraws(maxDrawCount)
    {
    }

    ~WPEPrototypeRenderPass() final
    {
        m_pass.reset();
        if (m_encoder)
            m_encoder->abandonRenderPass();
    }

private:
    void invalidate(const String& message)
    {
        m_pass.reset();
        if (RefPtr encoder = m_encoder)
            encoder->invalidate(message);
        else {
            Ref state = m_state;
            state->reportValidationError(message);
        }
    }

    bool validateRecording()
    {
        if (RefPtr encoder = m_encoder)
            return encoder->validatePassRecording();
        invalidate("WPE WebGPU render pass is invalid or has ended"_s);
        return false;
    }

    bool validateDraw()
    {
        if (!validateRecording())
            return false;
        if (!m_remainingDraws) {
            invalidate("WPE WebGPU render pass exceeded maxDrawCount"_s);
            return false;
        }
        --m_remainingDraws;
        return true;
    }

    void setPipeline(const RenderPipeline& pipeline) final
    {
        if (!validateRecording())
            return;
        auto* native = m_state->nativePipeline(pipeline);
        if (!native || !wpe_webgpu_pass_set_pipeline(m_pass.get(), native))
            invalidate("Invalid WPE WebGPU render pipeline"_s);
    }

    void setIndexBuffer(const Buffer& buffer, IndexFormat format, Size64 offset, std::optional<Size64> size) final
    {
        if (!validateRecording())
            return;
        auto* native = m_state->nativeBuffer(buffer);
        uint32_t indexBytes = format == IndexFormat::Uint16 ? 2 : 4;
        if (!native || !wpe_webgpu_pass_set_index_buffer(m_pass.get(), native, indexBytes, offset, size.value_or(0), size.has_value()))
            invalidate("Invalid WPE WebGPU index buffer"_s);
    }

    void setVertexBuffer(Index32 slot, const Buffer* buffer, Size64 offset, std::optional<Size64> size) final
    {
        if (!validateRecording())
            return;
        auto* native = buffer ? m_state->nativeBuffer(*buffer) : nullptr;
        if ((buffer && !native) || !wpe_webgpu_pass_set_vertex_buffer(m_pass.get(), slot, native, offset, size.value_or(0), size.has_value()))
            invalidate("Invalid WPE WebGPU vertex buffer"_s);
    }

    void draw(Size32 vertexCount, Size32 instanceCount, Size32 firstVertex, Size32 firstInstance) final
    {
        if (!validateDraw())
            return;
        if (!wpe_webgpu_pass_draw(m_pass.get(), vertexCount, instanceCount, firstVertex, firstInstance))
            invalidate("Native WPE WebGPU draw was rejected"_s);
    }

    void drawIndexed(Size32 indexCount, Size32 instanceCount, Size32 firstIndex, SignedOffset32 baseVertex, Size32 firstInstance) final
    {
        if (!validateDraw())
            return;
        if (!wpe_webgpu_pass_draw_indexed(m_pass.get(), indexCount, instanceCount, firstIndex, baseVertex, firstInstance))
            invalidate("Native WPE WebGPU indexed draw was rejected"_s);
    }

    void setBindGroup(Index32 index, const BindGroup* group, std::optional<Vector<BufferDynamicOffset>>&& offsets) final
    {
        auto span = offsets ? offsets->span() : std::span<const uint32_t> { };
        recordBindGroup(index, group, span);
    }

    void setBindGroup(Index32 index, const BindGroup* group, std::span<const uint32_t> offsets, Size64 start, Size32 length) final
    {
        if (start > offsets.size() || length > offsets.size() - start) {
            invalidate("WPE WebGPU dynamic offsets are out of bounds"_s);
            return;
        }
        recordBindGroup(index, group, offsets.subspan(static_cast<size_t>(start), length));
    }

    void recordBindGroup(Index32 index, const BindGroup* group, std::span<const uint32_t> offsets)
    {
        if (!validateRecording())
            return;
        auto* native = group ? m_state->nativeBindGroup(*group) : nullptr;
        if ((group && !native) || !wpe_webgpu_pass_set_bind_group(m_pass.get(), index, native, offsets.data(), offsets.size()))
            invalidate("Invalid WPE WebGPU bind group or dynamic offsets"_s);
    }

    void setViewport(float x, float y, float width, float height, float minDepth, float maxDepth) final
    {
        if (!validateRecording())
            return;
        if (!wpe_webgpu_pass_set_viewport(m_pass.get(), x, y, width, height, minDepth, maxDepth))
            invalidate("Invalid WPE WebGPU viewport"_s);
    }

    void setScissorRect(IntegerCoordinate x, IntegerCoordinate y, IntegerCoordinate width, IntegerCoordinate height) final
    {
        if (!validateRecording())
            return;
        if (!wpe_webgpu_pass_set_scissor(m_pass.get(), x, y, width, height))
            invalidate("Invalid WPE WebGPU scissor rectangle"_s);
    }

    void end() final
    {
        if (!m_encoder) {
            invalidate("WPE WebGPU render pass is invalid or has already ended"_s);
            return;
        }
        // Detach before reporting errors so this pass cannot affect later encoder work.
        auto encoder = std::exchange(m_encoder, nullptr);
        encoder->completeRenderPass(WTF::move(m_pass));
    }

    void rejectUnsupported()
    {
        invalidate("WPE WebGPU render pass operation is not supported"_s);
    }

    void drawIndirect(const Buffer&, Size64) final { rejectUnsupported(); }
    void drawIndexedIndirect(const Buffer&, Size64) final { rejectUnsupported(); }
    void pushDebugGroup(String&&) final { rejectUnsupported(); }
    void popDebugGroup() final { rejectUnsupported(); }
    void insertDebugMarker(String&&) final { rejectUnsupported(); }
    void setBlendConstant(Color) final { rejectUnsupported(); }
    void setStencilReference(StencilValue) final { rejectUnsupported(); }
    void beginOcclusionQuery(Size32) final { rejectUnsupported(); }
    void endOcclusionQuery() final { rejectUnsupported(); }
    void executeBundles(Vector<Ref<RenderBundle>>&&) final { rejectUnsupported(); }
    void setLabelInternal(const String&) final { }

    const Ref<WPEPrototypeDeviceState> m_state;
    RefPtr<WPEPrototypeCommandEncoder> m_encoder;
    NativePass m_pass { nullptr, wpe_webgpu_pass_release };
    uint64_t m_remainingDraws { 0 };
};

static Ref<RenderPassEncoder> createInvalidRenderPass(WPEPrototypeDeviceState& state, const RenderPassDescriptor& descriptor)
{
    auto pass = adoptRef(*new WPEPrototypeRenderPass(state));
    pass->setLabel(String { descriptor.label });
    return pass;
}

RefPtr<RenderPassEncoder> WPEPrototypeCommandEncoder::beginRenderPass(const RenderPassDescriptor& descriptor)
{
    if (!validateRecording())
        return createInvalidRenderPass(m_state, descriptor);
    if (!supportsRenderPass(descriptor)) {
        invalidate("WPE WebGPU render passes require one color view with clear or load and store"_s);
        return createInvalidRenderPass(m_state, descriptor);
    }
    const auto& attachment = *descriptor.colorAttachments[0];
    auto* weakView = std::get_if<const WeakRef<TextureView>>(&attachment.view);
    RefPtr<TextureView> view = weakView ? WeakPtr<TextureView> { *weakView }.get() : nullptr;
    auto* nativeView = view ? m_state->nativeView(*view) : nullptr;
    bool load = attachment.loadOp == LoadOp::Load;
    auto clear = load ? std::optional<ColorDict> { ColorDict { } } : resolveClearColor(attachment.clearValue);
    if (!nativeView || !clear) {
        invalidate("Invalid WPE WebGPU render attachment or clear color"_s);
        return createInvalidRenderPass(m_state, descriptor);
    }
    NativePass nativePass(wpe_webgpu_pass_create(m_encoder.get(), nativeView, load, clear->r, clear->g, clear->b, clear->a), wpe_webgpu_pass_release);
    if (!nativePass) {
        invalidate("Native WPE WebGPU render pass creation failed"_s);
        return createInvalidRenderPass(m_state, descriptor);
    }
    m_renderPassOpen = true;
    // WebCore's public descriptor supplies its default limit; an omitted internal limit is unbounded.
    auto pass = adoptRef(*new WPEPrototypeRenderPass(*this, WTF::move(nativePass), descriptor.maxDrawCount.value_or(std::numeric_limits<uint64_t>::max())));
    pass->setLabel(String { descriptor.label });
    return pass;
}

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
