#pragma once

#include "WPEWebGPUDevice.h"
#include <WebCore/WebGPUIndexFormat.h>
#include <wpe_webgpu_pass.h>

namespace WebCore::WebGPU {

using NativeRenderRecorder = std::unique_ptr<wpe_webgpu_render_recorder, decltype(&wpe_webgpu_render_recorder_release)>;

// The commands that render passes and render bundles share. A null recorder
// rejects each command.
template<typename Encoder>
class WPEWebGPURenderRecorder : public Encoder {
protected:
    WPEWebGPURenderRecorder(WPEPrototypeDeviceState& state, NativeRenderRecorder&& recorder)
        : m_state(state)
        , m_recorder(WTF::move(recorder))
    {
    }

    virtual void fail(const String&) = 0;
    virtual bool countDraw() { return true; }

    void record(bool accepted, ASCIILiteral operation)
    {
        if (!accepted)
            fail(takeWPENativeFailure(operation).message);
    }

    const Ref<WPEPrototypeDeviceState> m_state;
    NativeRenderRecorder m_recorder;

private:
    void setPipeline(const RenderPipeline& pipeline) final
    {
        record(wpe_webgpu_render_set_pipeline(m_recorder.get(), m_state->nativePipeline(pipeline)), "setPipeline"_s);
    }

    void setIndexBuffer(const Buffer& buffer, IndexFormat format, Size64 offset, std::optional<Size64> size) final
    {
        record(wpe_webgpu_render_set_index_buffer(m_recorder.get(), m_state->nativeBuffer(buffer), wpeNative(format), offset, size.value_or(0), size.has_value()), "setIndexBuffer"_s);
    }

    void setVertexBuffer(Index32 slot, const Buffer* buffer, Size64 offset, std::optional<Size64> size) final
    {
        auto* native = buffer ? m_state->nativeBuffer(*buffer) : nullptr;
        if (buffer && !native)
            return fail("setVertexBuffer failed: the buffer is invalid or belongs to another device"_s);
        record(wpe_webgpu_render_set_vertex_buffer(m_recorder.get(), slot, native, offset, size.value_or(0), size.has_value()), "setVertexBuffer"_s);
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
        record(wpe_webgpu_render_set_bind_group(m_recorder.get(), index, native, offsets.data(), offsets.size()), "setBindGroup"_s);
    }

    void draw(Size32 vertexCount, Size32 instanceCount, Size32 firstVertex, Size32 firstInstance) final
    {
        if (countDraw())
            record(wpe_webgpu_render_draw(m_recorder.get(), vertexCount, instanceCount, firstVertex, firstInstance), "draw"_s);
    }

    void drawIndexed(Size32 indexCount, Size32 instanceCount, Size32 firstIndex, SignedOffset32 baseVertex, Size32 firstInstance) final
    {
        if (countDraw())
            record(wpe_webgpu_render_draw_indexed(m_recorder.get(), indexCount, instanceCount, firstIndex, baseVertex, firstInstance), "drawIndexed"_s);
    }

    void drawIndirect(const Buffer& buffer, Size64 offset) final
    {
        if (countDraw())
            record(wpe_webgpu_render_draw_indirect(m_recorder.get(), m_state->nativeBuffer(buffer), offset, false), "drawIndirect"_s);
    }

    void drawIndexedIndirect(const Buffer& buffer, Size64 offset) final
    {
        if (countDraw())
            record(wpe_webgpu_render_draw_indirect(m_recorder.get(), m_state->nativeBuffer(buffer), offset, true), "drawIndexedIndirect"_s);
    }

    // Debug labels have no effect on the result, and no tool reads them here.
    void pushDebugGroup(String&&) final { }
    void popDebugGroup() final { }
    void insertDebugMarker(String&&) final { }
    void setLabelInternal(const String&) final { } // WebCore retains the label.
};

} // namespace WebCore::WebGPU
