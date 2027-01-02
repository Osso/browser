#include "config.h"
#include "WPEWebGPUDevice.h"

#include <WebCore/WebGPUSamplerDescriptor.h>
#include <memory>

namespace WebCore::WebGPU {

namespace {

using NativeSampler = std::unique_ptr<wpe_webgpu_sampler, decltype(&wpe_webgpu_sampler_release)>;

class WPEWebGPUSampler final : public Sampler {
public:
    explicit WPEWebGPUSampler(NativeSampler&& backing)
        : m_backing(WTF::move(backing))
    {
    }

    wpe_webgpu_sampler* native() const { return m_backing.get(); }

private:
    void setLabelInternal(const String&) final { } // WebCore retains the label.

    NativeSampler m_backing;
};

} // anonymous namespace

wpe_webgpu_sampler* WPEPrototypeDeviceState::nativeSampler(const Sampler& sampler) const
{
    if (!native() || !m_samplers.contains(sampler))
        return nullptr;
    return static_cast<const WPEWebGPUSampler&>(sampler).native();
}

RefPtr<Sampler> WPEPrototypeDeviceState::createSampler(const SamplerDescriptor& descriptor)
{
    wpe_webgpu_sampler_descriptor resolved {
        .address_mode_u = wpeNative(descriptor.addressModeU),
        .address_mode_v = wpeNative(descriptor.addressModeV),
        .address_mode_w = wpeNative(descriptor.addressModeW),
        .mag_filter = wpeNative(descriptor.magFilter),
        .min_filter = wpeNative(descriptor.minFilter),
        .mipmap_filter = wpeNative(descriptor.mipmapFilter),
        .lod_min_clamp = descriptor.lodMinClamp,
        .lod_max_clamp = descriptor.lodMaxClamp,
        .compare = wpeNative(descriptor.compare),
        .max_anisotropy = descriptor.maxAnisotropy,
    };
    NativeSampler backing(wpe_webgpu_sampler_create(native(), &resolved), wpe_webgpu_sampler_release);
    if (!backing) {
        reportNativeFailure("Sampler creation"_s);
        return nullptr;
    }
    auto sampler = adoptRef(*new WPEWebGPUSampler(WTF::move(backing)));
    sampler->setLabel(String { descriptor.label });
    m_samplers.add(sampler.get());
    return sampler;
}

} // namespace WebCore::WebGPU
