#include "config.h"
#include "WPEWebGPUVertexInput.h"

#include <WebCore/WebGPUVertexState.h>

namespace WebCore::WebGPU {

namespace {

std::optional<uint32_t> resolveVertexFormat(VertexFormat format)
{
    switch (format) {
    case VertexFormat::Float32:
        return WPE_WEBGPU_VERTEX_FORMAT_FLOAT32;
    case VertexFormat::Float32x2:
        return WPE_WEBGPU_VERTEX_FORMAT_FLOAT32X2;
    case VertexFormat::Float32x4:
        return WPE_WEBGPU_VERTEX_FORMAT_FLOAT32X4;
    case VertexFormat::Uint32:
        return WPE_WEBGPU_VERTEX_FORMAT_UINT32;
    default:
        return std::nullopt;
    }
}

std::optional<Vector<wpe_webgpu_vertex_attribute>> convertAttributes(const VertexBufferLayout& buffer)
{
    Vector<wpe_webgpu_vertex_attribute> attributes;
    for (auto& attribute : buffer.attributes) {
        auto format = resolveVertexFormat(attribute.format);
        if (!format)
            return std::nullopt;
        attributes.append(wpe_webgpu_vertex_attribute { *format, attribute.offset, attribute.shaderLocation });
    }
    return attributes;
}

} // anonymous namespace

std::optional<WPEWebGPUVertexInput> WPEWebGPUVertexInput::convert(const VertexState& vertex)
{
    WPEWebGPUVertexInput input;
    for (auto& buffer : vertex.buffers) {
        // The native layout cannot represent null slots. Never shift later slots.
        if (!buffer || (buffer->stepMode != VertexStepMode::Vertex && buffer->stepMode != VertexStepMode::Instance))
            return std::nullopt;
        auto attributes = convertAttributes(*buffer);
        if (!attributes)
            return std::nullopt;
        input.m_buffers.append(Buffer { buffer->arrayStride, buffer->stepMode == VertexStepMode::Instance, WTF::move(*attributes) });
    }
    return input;
}

Vector<wpe_webgpu_vertex_buffer_layout> WPEWebGPUVertexInput::nativeBuffers() const
{
    Vector<wpe_webgpu_vertex_buffer_layout> buffers;
    // Populate native pointers only after all owned attribute storage is stable.
    for (auto& buffer : m_buffers)
        buffers.append(wpe_webgpu_vertex_buffer_layout { buffer.stride, buffer.perInstance, buffer.attributes.span().data(), buffer.attributes.size() });
    return buffers;
}

} // namespace WebCore::WebGPU
