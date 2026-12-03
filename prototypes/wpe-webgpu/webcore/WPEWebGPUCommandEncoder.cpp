#include "config.h"
#include "WPEWebGPUCommandEncoder.h"

#include "WPEWebGPUDevice.h"
#include "WPEWebGPUTexture.h"
#include <WebCore/WebGPURenderPipeline.h>
#include <cmath>
#include <limits>
#include <memory>
#include <utility>
#include <wpe_webgpu_command.h>
#include <wpe_webgpu_pipeline.h>

namespace WebCore::WebGPU {

namespace {

using NativeEncoder = std::unique_ptr<wpe_webgpu_command_encoder, decltype(&wpe_webgpu_command_encoder_release)>;

struct DrawRange {
    Size32 firstVertex;
    Size32 vertexCount;
};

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
        && attachment.loadOp == LoadOp::Clear && attachment.storeOp == StoreOp::Store;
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

    void completeRenderPass(const TextureView& view, const RenderPipeline* pipeline, std::optional<DrawRange> draw, ColorDict clear)
    {
        m_renderPassOpen = false;
        if (!validateRecording())
            return;
        auto* nativeView = m_state->nativeView(view);
        if (!nativeView) {
            invalidate("Invalid WPE WebGPU render attachment"_s);
            return;
        }
        bool recorded;
        if (draw)
            recorded = wpe_webgpu_command_encoder_draw(m_encoder.get(), m_state->nativePipeline(*pipeline), nativeView, draw->firstVertex, draw->vertexCount, clear.r, clear.g, clear.b, clear.a);
        else
            recorded = wpe_webgpu_command_encoder_clear_color(m_encoder.get(), nativeView, clear.r, clear.g, clear.b, clear.a);
        if (!recorded)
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

    void copyTextureToTexture(const ImageCopyTexture&, const ImageCopyTexture&, const Extent3D&) final
    {
        invalidate("WPE WebGPU texture-to-texture copies are not supported"_s);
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
        , m_clear { }
        , m_allowsDraw(false)
    {
    }

    WPEPrototypeRenderPass(WPEPrototypeCommandEncoder& encoder, TextureView& view, ColorDict clear, bool allowsDraw)
        : m_state(encoder.m_state)
        , m_encoder(&encoder)
        , m_view(&view)
        , m_clear(clear)
        , m_allowsDraw(allowsDraw)
    {
    }

    ~WPEPrototypeRenderPass() final
    {
        if (m_encoder)
            m_encoder->abandonRenderPass();
    }

private:
    void invalidate(const String& message)
    {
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

    void setPipeline(const RenderPipeline& pipeline) final
    {
        if (!validateRecording())
            return;
        if (m_pipeline || !m_state->nativePipeline(pipeline)) {
            invalidate("WPE WebGPU render pass requires one pipeline from the encoder device"_s);
            return;
        }
        m_pipeline = &pipeline;
    }

    void draw(Size32 vertexCount, Size32 instanceCount, Size32 firstVertex, Size32 firstInstance) final
    {
        if (!validateRecording())
            return;
        if (!m_pipeline || m_draw || !m_allowsDraw || instanceCount != 1 || firstInstance
            || vertexCount > std::numeric_limits<Size32>::max() - firstVertex) {
            invalidate("WPE WebGPU render pass requires one non-instanced draw with a valid vertex range and a pipeline"_s);
            return;
        }
        m_draw = DrawRange { firstVertex, vertexCount };
    }

    void end() final
    {
        if (!m_encoder) {
            invalidate("WPE WebGPU render pass is invalid or has already ended"_s);
            return;
        }
        // Detach before reporting errors so this pass cannot affect later encoder work.
        auto encoder = std::exchange(m_encoder, nullptr);
        auto view = std::exchange(m_view, nullptr);
        auto pipeline = std::exchange(m_pipeline, nullptr);
        if (pipeline && !m_draw) {
            encoder->abandonRenderPass();
            m_state->reportValidationError("WPE WebGPU does not support setting a pipeline without drawing"_s);
            return;
        }
        encoder->completeRenderPass(*view, pipeline.get(), m_draw, m_clear);
    }

    void rejectUnsupported()
    {
        invalidate("WPE WebGPU render pass operation is not supported"_s);
    }

    void setIndexBuffer(const Buffer&, IndexFormat, Size64, std::optional<Size64>) final { rejectUnsupported(); }
    void setVertexBuffer(Index32, const Buffer*, Size64, std::optional<Size64>) final { rejectUnsupported(); }
    void drawIndexed(Size32, Size32, Size32, SignedOffset32, Size32) final { rejectUnsupported(); }
    void drawIndirect(const Buffer&, Size64) final { rejectUnsupported(); }
    void drawIndexedIndirect(const Buffer&, Size64) final { rejectUnsupported(); }
    void setBindGroup(Index32, const BindGroup*, std::optional<Vector<BufferDynamicOffset>>&&) final { rejectUnsupported(); }
    void setBindGroup(Index32, const BindGroup*, std::span<const uint32_t>, Size64, Size32) final { rejectUnsupported(); }
    void pushDebugGroup(String&&) final { rejectUnsupported(); }
    void popDebugGroup() final { rejectUnsupported(); }
    void insertDebugMarker(String&&) final { rejectUnsupported(); }
    void setViewport(float, float, float, float, float, float) final { rejectUnsupported(); }
    void setScissorRect(IntegerCoordinate, IntegerCoordinate, IntegerCoordinate, IntegerCoordinate) final { rejectUnsupported(); }
    void setBlendConstant(Color) final { rejectUnsupported(); }
    void setStencilReference(StencilValue) final { rejectUnsupported(); }
    void beginOcclusionQuery(Size32) final { rejectUnsupported(); }
    void endOcclusionQuery() final { rejectUnsupported(); }
    void executeBundles(Vector<Ref<RenderBundle>>&&) final { rejectUnsupported(); }
    void setLabelInternal(const String&) final { }

    const Ref<WPEPrototypeDeviceState> m_state;
    RefPtr<WPEPrototypeCommandEncoder> m_encoder;
    RefPtr<TextureView> m_view;
    RefPtr<const RenderPipeline> m_pipeline;
    const ColorDict m_clear;
    const bool m_allowsDraw;
    std::optional<DrawRange> m_draw;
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
        invalidate("WPE WebGPU render passes require one color view with clear load and store"_s);
        return createInvalidRenderPass(m_state, descriptor);
    }
    const auto& attachment = *descriptor.colorAttachments[0];
    auto* weakView = std::get_if<const WeakRef<TextureView>>(&attachment.view);
    RefPtr<TextureView> view = weakView ? WeakPtr<TextureView> { *weakView }.get() : nullptr;
    auto clear = resolveClearColor(attachment.clearValue);
    if (!view || !m_state->nativeView(*view) || !clear) {
        invalidate("Invalid WPE WebGPU render attachment or clear color"_s);
        return createInvalidRenderPass(m_state, descriptor);
    }
    m_renderPassOpen = true;
    auto pass = adoptRef(*new WPEPrototypeRenderPass(*this, *view, *clear, descriptor.maxDrawCount.value_or(1) > 0));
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
