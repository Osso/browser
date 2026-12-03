#include "config.h"
#include "WPEWebGPUBuffer.h"

#include "WPEWebGPUDevice.h"
#include <WebCore/WebGPUBufferDescriptor.h>
#include <limits>
#include <wtf/Assertions.h>
#include <wtf/StdLibExtras.h>

namespace WebCore::WebGPU {

static bool validMappedRange(Size64 offset, Size64 size, Size64 limit)
{
    return !(offset % 8) && !(size % 4) && offset <= limit && size <= limit - offset;
}

RefPtr<WPEWebGPUBuffer> WPEWebGPUBuffer::create(wpe_webgpu_device* device, const BufferDescriptor& descriptor, WPEPrototypeDeviceState* owner)
{
    NativeBuffer backing(wpe_webgpu_buffer_create(device, descriptor.size, descriptor.usage, descriptor.mappedAtCreation), wpe_webgpu_buffer_release);
    if (!backing)
        return nullptr;

    auto buffer = adoptRef(*new WPEWebGPUBuffer(WTF::move(backing), descriptor.size, owner));
    if (descriptor.mappedAtCreation && !buffer->allocateMapping({ MapMode::Write, 0, descriptor.size }))
        return nullptr;
    buffer->setLabel(String { descriptor.label });
    return buffer;
}

WPEWebGPUBuffer::WPEWebGPUBuffer(NativeBuffer&& backing, Size64 size, WPEPrototypeDeviceState* owner)
    : m_backing(WTF::move(backing))
    , m_size(size)
    , m_owner(owner)
{
}

WPEWebGPUBuffer::~WPEWebGPUBuffer() = default;

bool WPEWebGPUBuffer::allocateMapping(Mapping mapping)
{
    // The caller already validated the range against m_size.
    auto end = mapping.offset + mapping.size;
    if (end > std::numeric_limits<size_t>::max() || !m_staging.tryGrow(static_cast<size_t>(end)))
        return false;
    m_staging.fill(0);
    m_mapping = mapping;
    return true;
}

void WPEWebGPUBuffer::mapAsync(MapModeFlags flags, Size64 offset, std::optional<Size64> requestedSize, CompletionHandler<void(bool)>&& callback)
{
    if (m_mapping || offset > m_size)
        return callback(false);
    auto size = requestedSize.value_or(m_size - offset);
    if (!validMappedRange(offset, size, m_size))
        return callback(false);
    if (flags != MapMode::Read && flags != MapMode::Write)
        return callback(false);
    auto mode = flags == MapMode::Read ? MapMode::Read : MapMode::Write;
    auto nativeMode = mode == MapMode::Read ? WPE_WEBGPU_MAP_READ : WPE_WEBGPU_MAP_WRITE;
    if (!allocateMapping({ mode, offset, size }))
        return callback(false);
    if (!wpe_webgpu_buffer_map(m_backing.get(), nativeMode, offset, size)) {
        m_mapping.reset();
        m_staging.clear();
        return callback(false);
    }

    if (mode == MapMode::Read) {
        auto range = m_staging.mutableSpan().subspan(static_cast<size_t>(offset), static_cast<size_t>(size));
        if (!wpe_webgpu_buffer_read_mapped(m_backing.get(), offset, range.data(), range.size())) {
            unmap();
            return callback(false);
        }
    }
    callback(true);
}

bool WPEWebGPUBuffer::containsMappedRange(Size64 offset, Size64 size) const
{
    if (!m_mapping || offset < m_mapping->offset)
        return false;
    return validMappedRange(offset, size, m_mapping->offset + m_mapping->size);
}

void WPEWebGPUBuffer::getMappedRange(Size64 offset, std::optional<Size64> requestedSize, NOESCAPE const Function<void(std::span<uint8_t>)>& callback)
{
    if (offset > m_size)
        return callback({ });
    auto size = requestedSize.value_or(m_size - offset);
    if (!containsMappedRange(offset, size))
        return callback({ });
    callback(m_staging.mutableSpan().subspan(static_cast<size_t>(offset), static_cast<size_t>(size)));
}

std::span<uint8_t> WPEWebGPUBuffer::getBufferContents()
{
    if (!m_mapping || m_mapping->mode != MapMode::Write)
        return { };
    return m_staging.mutableSpan();
}

void WPEWebGPUBuffer::copyFrom(std::span<const uint8_t> data, size_t offset)
{
    if (!m_mapping || m_mapping->mode != MapMode::Write || !containsMappedRange(offset, data.size()))
        return;
    memcpySpan(m_staging.mutableSpan().subspan(offset, data.size()), data);
}

bool WPEWebGPUBuffer::write(wpe_webgpu_device* device, uint64_t offset, std::span<const uint8_t> data) const
{
    return wpe_webgpu_buffer_write(device, m_backing.get(), offset, data.data(), data.size());
}

void WPEWebGPUBuffer::unmap()
{
    if (m_mapping && m_mapping->mode == MapMode::Write) {
        auto offset = m_mapping->offset;
        auto range = m_staging.span().subspan(static_cast<size_t>(offset), static_cast<size_t>(m_mapping->size));
        if (!wpe_webgpu_buffer_write_mapped(m_backing.get(), offset, range.data(), range.size()))
            generateAValidationError();
    }
    wpe_webgpu_buffer_unmap(m_backing.get());
    m_mapping.reset();
    m_staging.clear();
}

void WPEWebGPUBuffer::destroy()
{
    m_mapping.reset();
    m_staging.clear();
    wpe_webgpu_buffer_destroy(m_backing.get());
}

void WPEWebGPUBuffer::generateAValidationError()
{
    if (m_owner) {
        m_owner->reportValidationError("WPE WebGPU buffer validation failed"_s);
        return;
    }
    WTFLogAlways("WPE WebGPU buffer validation failed");
}

void WPEWebGPUBuffer::setLabelInternal(const String&)
{
    // Buffer stores the label; wgpu has no buffer label mutation API.
}

RefPtr<Buffer> createWPEPrototypeBuffer(wpe_webgpu_device* device, const BufferDescriptor& descriptor)
{
    return WPEWebGPUBuffer::create(device, descriptor);
}

} // namespace WebCore::WebGPU
