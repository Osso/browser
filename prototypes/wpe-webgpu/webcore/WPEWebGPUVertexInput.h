#pragma once

#include <optional>
#include <wpe_webgpu_vertex_pipeline.h>
#include <wtf/Vector.h>

namespace WebCore::WebGPU {

struct VertexState;

class WPEWebGPUVertexInput {
public:
    static std::optional<WPEWebGPUVertexInput> convert(const VertexState&);

    // The returned layouts borrow attributes from this object.
    Vector<wpe_webgpu_vertex_buffer_layout> nativeBuffers() const;

private:
    struct Buffer {
        uint64_t stride;
        bool perInstance;
        Vector<wpe_webgpu_vertex_attribute> attributes;
    };

    Vector<Buffer> m_buffers;
};

} // namespace WebCore::WebGPU
