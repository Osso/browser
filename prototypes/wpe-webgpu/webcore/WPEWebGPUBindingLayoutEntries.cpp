#include "config.h"
#include "WPEWebGPUBindingLayoutEntries.h"

#include "WPEWebGPUNative.h"
#include <WebCore/WebGPUBindGroupLayoutDescriptor.h>

namespace WebCore::WebGPU {

static std::optional<wpe_webgpu_bind_group_layout_entry> convertEntry(const BindGroupLayoutEntry& entry)
{
    unsigned bindingTypes = entry.buffer.has_value() + entry.sampler.has_value() + entry.texture.has_value() + entry.storageTexture.has_value();
    if (bindingTypes != 1 || entry.externalTexture)
        return std::nullopt;

    wpe_webgpu_bind_group_layout_entry native { };
    native.binding = entry.binding;
    native.visibility = entry.visibility.toRaw();
    if (entry.buffer) {
        native.kind = WPE_WEBGPU_BINDING_BUFFER;
        native.kind_type = wpeNative(entry.buffer->type);
        native.has_dynamic_offset = entry.buffer->hasDynamicOffset;
        native.min_binding_size = entry.buffer->minBindingSize;
    } else if (entry.sampler) {
        native.kind = WPE_WEBGPU_BINDING_SAMPLER;
        native.kind_type = wpeNative(entry.sampler->type);
    } else if (entry.texture) {
        native.kind = WPE_WEBGPU_BINDING_TEXTURE;
        native.kind_type = wpeNative(entry.texture->sampleType);
        native.view_dimension = wpeNative(entry.texture->viewDimension);
        native.multisampled = entry.texture->multisampled;
    } else {
        native.kind = WPE_WEBGPU_BINDING_STORAGE_TEXTURE;
        native.kind_type = wpeNative(entry.storageTexture->access);
        native.format = wpeNative(entry.storageTexture->format);
        native.view_dimension = wpeNative(entry.storageTexture->viewDimension);
    }
    return native;
}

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
