#include "config.h"
#include "WPEWebGPUBindingLayoutEntries.h"

#include <WebCore/WebGPUBindGroupLayoutDescriptor.h>

namespace WebCore::WebGPU {

namespace {

std::optional<uint32_t> bufferKind(BufferBindingType type)
{
    switch (type) {
    case BufferBindingType::Uniform:
        return WPE_WEBGPU_BINDING_UNIFORM_BUFFER;
    case BufferBindingType::ReadOnlyStorage:
        return WPE_WEBGPU_BINDING_READ_ONLY_STORAGE_BUFFER;
    default:
        return std::nullopt;
    }
}

std::optional<uint32_t> textureKind(const TextureBindingLayout& texture)
{
    if (texture.multisampled || texture.viewDimension != TextureViewDimension::_2d)
        return std::nullopt;
    switch (texture.sampleType) {
    case TextureSampleType::Float:
        return WPE_WEBGPU_BINDING_FLOAT_TEXTURE_2D;
    case TextureSampleType::UnfilterableFloat:
        return WPE_WEBGPU_BINDING_UNFILTERABLE_FLOAT_TEXTURE_2D;
    default:
        return std::nullopt;
    }
}

std::optional<wpe_webgpu_bind_group_layout_entry> convertEntry(const BindGroupLayoutEntry& entry)
{
    constexpr ShaderStageFlags supportedStages { ShaderStage::Vertex, ShaderStage::Fragment, ShaderStage::Compute };
    static_assert(static_cast<uint32_t>(ShaderStage::Vertex) == WPE_WEBGPU_SHADER_STAGE_VERTEX);
    static_assert(static_cast<uint32_t>(ShaderStage::Fragment) == WPE_WEBGPU_SHADER_STAGE_FRAGMENT);
    static_assert(static_cast<uint32_t>(ShaderStage::Compute) == WPE_WEBGPU_SHADER_STAGE_COMPUTE);
    if (!entry.visibility.containsOnly(supportedStages) || entry.storageTexture || entry.externalTexture)
        return std::nullopt;
    unsigned selectedKinds = entry.buffer.has_value() + entry.sampler.has_value() + entry.texture.has_value();
    if (selectedKinds != 1)
        return std::nullopt;

    auto visibility = entry.visibility.toRaw();
    if (entry.buffer) {
        auto kind = bufferKind(entry.buffer->type);
        if (!kind)
            return std::nullopt;
        return wpe_webgpu_bind_group_layout_entry { entry.binding, visibility, *kind, entry.buffer->hasDynamicOffset, entry.buffer->minBindingSize };
    }
    if (entry.texture) {
        auto kind = textureKind(*entry.texture);
        if (!kind)
            return std::nullopt;
        return wpe_webgpu_bind_group_layout_entry { entry.binding, visibility, *kind, 0, 0 };
    }
    if (entry.sampler->type != SamplerBindingType::Filtering)
        return std::nullopt;
    return wpe_webgpu_bind_group_layout_entry { entry.binding, visibility, WPE_WEBGPU_BINDING_FILTERING_SAMPLER, 0, 0 };
}

} // anonymous namespace

std::optional<Vector<wpe_webgpu_bind_group_layout_entry>> convertWPEPrototypeBindGroupLayoutEntries(const BindGroupLayoutDescriptor& descriptor)
{
    Vector<wpe_webgpu_bind_group_layout_entry> entries;
    for (auto& entry : descriptor.entries) {
        auto converted = convertEntry(entry);
        if (!converted)
            return std::nullopt;
        entries.append(*converted);
    }
    return entries;
}

} // namespace WebCore::WebGPU
