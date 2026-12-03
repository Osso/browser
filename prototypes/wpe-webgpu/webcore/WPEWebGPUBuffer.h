#pragma once

#include <WebCore/WebGPUBuffer.h>
#include <memory>
#include <wpe_webgpu_buffer.h>
#include <wtf/RefPtr.h>
#include <wtf/Vector.h>

namespace WebCore::WebGPU {

struct BufferDescriptor;
class WPEPrototypeDeviceState;

class WPEWebGPUBuffer final : public Buffer {
public:
    static RefPtr<WPEWebGPUBuffer> create(wpe_webgpu_device*, const BufferDescriptor&, WPEPrototypeDeviceState* owner = nullptr);
    ~WPEWebGPUBuffer() final;

    wpe_webgpu_buffer* native() const { return m_backing.get(); }
    bool write(wpe_webgpu_device*, uint64_t offset, std::span<const uint8_t>) const;

private:
    using NativeBuffer = std::unique_ptr<wpe_webgpu_buffer, decltype(&wpe_webgpu_buffer_release)>;
    struct Mapping {
        MapMode mode;
        Size64 offset;
        Size64 size;
    };

    WPEWebGPUBuffer(NativeBuffer&&, Size64, WPEPrototypeDeviceState*);
    bool allocateMapping(Mapping);
    bool containsMappedRange(Size64 offset, Size64 size) const;

    void mapAsync(MapModeFlags, Size64, std::optional<Size64>, CompletionHandler<void(bool)>&&) final;
    void getMappedRange(Size64, std::optional<Size64>, NOESCAPE const Function<void(std::span<uint8_t>)>&) final;
    void unmap() final;
    void destroy() final;
    void generateAValidationError() final;
    std::span<uint8_t> getBufferContents() final;
    void copyFrom(std::span<const uint8_t>, size_t offset) final;
    void setLabelInternal(const String&) final;

    NativeBuffer m_backing;
    Size64 m_size;
    RefPtr<WPEPrototypeDeviceState> m_owner;
    std::optional<Mapping> m_mapping;
    // RemoteBuffer copies with absolute buffer offsets. Keep the initialized
    // prefix so its spans can use those offsets, but upload only the mapped range.
    Vector<uint8_t> m_staging;
};

RefPtr<Buffer> createWPEPrototypeBuffer(wpe_webgpu_device*, const BufferDescriptor&);

} // namespace WebCore::WebGPU
