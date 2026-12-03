#include "config.h"
#include "WPEWebGPUBindGroup.h"

#include "WPEWebGPUDevice.h"
#include <WebCore/WebGPUBindGroupDescriptor.h>

namespace WebCore::WebGPU {

namespace {

String convertResource(WPEPrototypeDeviceState& state, const BindingResource& resource, wpe_webgpu_bind_group_entry& entry)
{
    return WTF::switchOn(resource,
        [&](const BufferBinding& binding) -> String {
            WeakPtr<Buffer> buffer = binding.buffer;
            if (buffer)
                entry.buffer = state.nativeBuffer(*buffer);
            if (!entry.buffer)
                return "WPE WebGPU bind group buffer is invalid or belongs to another device"_s;
            entry.offset = binding.offset;
            entry.size = binding.size.value_or(0);
            entry.has_size = binding.size.has_value();
            return { };
        },
        [&](const std::reference_wrapper<TextureView>& view) -> String {
            entry.texture_view = state.nativeView(view.get());
            if (!entry.texture_view)
                return "WPE WebGPU bind group texture view is invalid or belongs to another device"_s;
            return { };
        },
        [&](const std::reference_wrapper<Sampler>& sampler) -> String {
            entry.sampler = state.nativeSampler(sampler.get());
            if (!entry.sampler)
                return "WPE WebGPU bind group sampler is invalid or belongs to another device"_s;
            return { };
        },
        [](const std::reference_wrapper<Texture>&) -> String {
            return "WPE WebGPU bind groups require texture views, not textures"_s;
        },
        [](const std::reference_wrapper<ExternalTexture>&) -> String {
            return "WPE WebGPU bind groups do not support external textures"_s;
        });
}

} // anonymous namespace

WPEWebGPUBindGroup::WPEWebGPUBindGroup(NativeBindGroup&& backing)
    : m_backing(WTF::move(backing))
{
}

RefPtr<BindGroup> WPEPrototypeDeviceState::createBindGroup(const BindGroupDescriptor& descriptor)
{
    if (!native()) {
        reportValidationError("Cannot create WPE WebGPU bind group on a lost device"_s);
        return nullptr;
    }
    WeakPtr<BindGroupLayout> layout = descriptor.layout;
    auto* backingLayout = layout ? nativeLayout(*layout) : nullptr;
    if (!backingLayout) {
        reportValidationError("Invalid WPE WebGPU bind group layout"_s);
        return nullptr;
    }

    Vector<wpe_webgpu_bind_group_entry> entries;
    for (auto& source : descriptor.entries) {
        wpe_webgpu_bind_group_entry entry { };
        entry.binding = source.binding;
        auto error = convertResource(*this, source.resource, entry);
        if (!error.isNull()) {
            reportValidationError(error);
            return nullptr;
        }
        entries.append(entry);
    }

    // Native creation retains the layout and resources and validates their live
    // state, including destroyed buffers and views of destroyed textures.
    bool descriptorRejected = false;
    WPEWebGPUBindGroup::NativeBindGroup backing(wpe_webgpu_bind_group_create(native(), backingLayout, entries.span().data(), entries.size(), &descriptorRejected), wpe_webgpu_bind_group_release);
    if (!backing) {
        if (descriptorRejected)
            reportValidationError("Native WPE WebGPU bind group descriptor was rejected"_s);
        else
            reportInternalError("Native WPE WebGPU bind group creation failed"_s);
        return nullptr;
    }

    auto group = adoptRef(*new WPEWebGPUBindGroup(WTF::move(backing)));
    group->setLabel(String { descriptor.label });
    m_bindGroups.add(group.get());
    return group;
}

wpe_webgpu_bind_group* WPEPrototypeDeviceState::nativeBindGroup(const BindGroup& group) const
{
    if (!native() || !m_bindGroups.contains(group))
        return nullptr;
    return static_cast<const WPEWebGPUBindGroup&>(group).native();
}

} // namespace WebCore::WebGPU
