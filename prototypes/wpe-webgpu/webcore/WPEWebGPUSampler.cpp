#include "config.h"
#include "WPEWebGPUSampler.h"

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

std::optional<uint32_t> addressMode(AddressMode mode)
{
    switch (mode) {
    case AddressMode::ClampToEdge:
        return WPE_WEBGPU_SAMPLER_ADDRESS_CLAMP_TO_EDGE;
    case AddressMode::Repeat:
        return WPE_WEBGPU_SAMPLER_ADDRESS_REPEAT;
    case AddressMode::MirrorRepeat:
        return WPE_WEBGPU_SAMPLER_ADDRESS_MIRROR_REPEAT;
    }
    return std::nullopt;
}

template<typename Mode> std::optional<uint32_t> filterMode(Mode mode)
{
    switch (mode) {
    case Mode::Nearest:
        return WPE_WEBGPU_SAMPLER_FILTER_NEAREST;
    case Mode::Linear:
        return WPE_WEBGPU_SAMPLER_FILTER_LINEAR;
    }
    return std::nullopt;
}

std::optional<uint32_t> compareFunction(std::optional<CompareFunction> compare)
{
    if (!compare)
        return WPE_WEBGPU_SAMPLER_COMPARE_NONE;
    switch (*compare) {
    case CompareFunction::Never:
        return WPE_WEBGPU_SAMPLER_COMPARE_NEVER;
    case CompareFunction::Less:
        return WPE_WEBGPU_SAMPLER_COMPARE_LESS;
    case CompareFunction::Equal:
        return WPE_WEBGPU_SAMPLER_COMPARE_EQUAL;
    case CompareFunction::LessEqual:
        return WPE_WEBGPU_SAMPLER_COMPARE_LESS_EQUAL;
    case CompareFunction::Greater:
        return WPE_WEBGPU_SAMPLER_COMPARE_GREATER;
    case CompareFunction::NotEqual:
        return WPE_WEBGPU_SAMPLER_COMPARE_NOT_EQUAL;
    case CompareFunction::GreaterEqual:
        return WPE_WEBGPU_SAMPLER_COMPARE_GREATER_EQUAL;
    case CompareFunction::Always:
        return WPE_WEBGPU_SAMPLER_COMPARE_ALWAYS;
    }
    return std::nullopt;
}

std::optional<wpe_webgpu_sampler_descriptor> nativeDescriptor(const SamplerDescriptor& descriptor)
{
    auto u = addressMode(descriptor.addressModeU);
    auto v = addressMode(descriptor.addressModeV);
    auto w = addressMode(descriptor.addressModeW);
    auto mag = filterMode(descriptor.magFilter);
    auto min = filterMode(descriptor.minFilter);
    auto mipmap = filterMode(descriptor.mipmapFilter);
    auto compare = compareFunction(descriptor.compare);
    if (!u || !v || !w || !mag || !min || !mipmap || !compare)
        return std::nullopt;
    return wpe_webgpu_sampler_descriptor {
        .address_mode_u = *u,
        .address_mode_v = *v,
        .address_mode_w = *w,
        .mag_filter = *mag,
        .min_filter = *min,
        .mipmap_filter = *mipmap,
        .lod_min_clamp = descriptor.lodMinClamp,
        .lod_max_clamp = descriptor.lodMaxClamp,
        .compare = *compare,
        .max_anisotropy = descriptor.maxAnisotropy,
    };
}

} // anonymous namespace

wpe_webgpu_sampler* WPEPrototypeDeviceState::nativeSampler(const Sampler& sampler) const
{
    if (!native() || !m_samplers.contains(sampler))
        return nullptr;
    auto* backing = static_cast<const WPEWebGPUSampler&>(sampler).native();
    return wpe_webgpu_sampler_is_for_device(backing, native()) ? backing : nullptr;
}

RefPtr<Sampler> createWPEPrototypeSampler(wpe_webgpu_device* device, const SamplerDescriptor& descriptor)
{
    auto converted = nativeDescriptor(descriptor);
    if (!device || !converted)
        return nullptr;
    NativeSampler backing(wpe_webgpu_sampler_create(device, &*converted), wpe_webgpu_sampler_release);
    if (!backing)
        return nullptr;
    auto sampler = adoptRef(*new WPEWebGPUSampler(WTF::move(backing)));
    sampler->setLabel(String { descriptor.label });
    return sampler;
}

} // namespace WebCore::WebGPU
