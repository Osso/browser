#include "config.h"
#include "WPEWebGPUTexture.h"

#include <WebCore/WebGPUTextureDescriptor.h>
#include <WebCore/WebGPUTextureView.h>
#include <WebCore/WebGPUTextureViewDescriptor.h>
#include <memory>
#include <wpe_webgpu_texture.h>
#include <wtf/Assertions.h>

namespace WebCore::WebGPU {

static std::optional<Extent3DDict> resolveExtent(const Extent3D& extent)
{
    return WTF::switchOn(extent, [](const Vector<IntegerCoordinate>& coordinates) -> std::optional<Extent3DDict> {
        if (coordinates.isEmpty() || coordinates.size() > 3)
            return std::nullopt;
        return Extent3DDict { coordinates[0], coordinates.size() > 1 ? coordinates[1] : 1, coordinates.size() > 2 ? coordinates[2] : 1 };
    }, [](const Extent3DDict& dimensions) -> std::optional<Extent3DDict> {
        return dimensions;
    });
}

static std::optional<uint32_t> nativeFormat(TextureFormat format)
{
    switch (format) {
    case TextureFormat::Rgba8unorm:
        return WPE_WEBGPU_TEXTURE_FORMAT_RGBA8_UNORM;
    case TextureFormat::Bgra8unorm:
        return WPE_WEBGPU_TEXTURE_FORMAT_BGRA8_UNORM;
    default:
        return std::nullopt;
    }
}

static std::optional<wpe_webgpu_texture_descriptor> resolveDescriptor(const TextureDescriptor& descriptor)
{
    constexpr TextureUsageFlags supportedUsage { TextureUsage::CopySource, TextureUsage::CopyDestination, TextureUsage::TextureBinding, TextureUsage::RenderAttachment };
    static_assert(static_cast<uint32_t>(TextureUsage::CopySource) == WPE_WEBGPU_TEXTURE_COPY_SRC);
    static_assert(static_cast<uint32_t>(TextureUsage::CopyDestination) == WPE_WEBGPU_TEXTURE_COPY_DST);
    static_assert(static_cast<uint32_t>(TextureUsage::TextureBinding) == WPE_WEBGPU_TEXTURE_BINDING);
    static_assert(static_cast<uint32_t>(TextureUsage::RenderAttachment) == WPE_WEBGPU_TEXTURE_RENDER_ATTACHMENT);

    auto extent = resolveExtent(descriptor.size);
    auto format = nativeFormat(descriptor.format);
    if (!extent || !extent->width || !extent->height || extent->depthOrArrayLayers != 1 || !format)
        return std::nullopt;
    if (descriptor.dimension != TextureDimension::_2d || descriptor.mipLevelCount != 1 || descriptor.sampleCount != 1)
        return std::nullopt;
    if (!descriptor.usage || !descriptor.usage.containsOnly(supportedUsage) || !descriptor.viewFormats.isEmpty())
        return std::nullopt;

    return wpe_webgpu_texture_descriptor {
        extent->width, extent->height, extent->depthOrArrayLayers,
        descriptor.mipLevelCount, descriptor.sampleCount, WPE_WEBGPU_TEXTURE_DIMENSION_2D,
        *format, descriptor.usage.toRaw()
    };
}

static bool isDefaultView(const TextureViewDescriptor& descriptor, TextureFormat format, TextureUsageFlags usage)
{
    return descriptor.format.value_or(format) == format
        && descriptor.dimension.value_or(TextureViewDimension::_2d) == TextureViewDimension::_2d
        && (!descriptor.usage || descriptor.usage == usage)
        && descriptor.aspect == TextureAspect::All
        && !descriptor.baseMipLevel && descriptor.mipLevelCount.value_or(1) == 1
        && !descriptor.baseArrayLayer && descriptor.arrayLayerCount.value_or(1) == 1;
}

using NativeTexture = std::unique_ptr<wpe_webgpu_texture, decltype(&wpe_webgpu_texture_release)>;
using NativeTextureView = std::unique_ptr<wpe_webgpu_texture_view, decltype(&wpe_webgpu_texture_view_release)>;

class WPEWebGPUTextureView final : public TextureView {
public:
    explicit WPEWebGPUTextureView(NativeTextureView&& backing)
        : m_backing(WTF::move(backing))
    {
    }

private:
    void setLabelInternal(const String&) final { } // WebCore retains the label.

    NativeTextureView m_backing;
};

class WPEWebGPUTexture final : public Texture {
public:
    WPEWebGPUTexture(NativeTexture&& backing, TextureFormat format, TextureUsageFlags usage)
        : m_backing(WTF::move(backing))
        , m_format(format)
        , m_usage(usage)
    {
    }

private:
    RefPtr<TextureView> createView(const std::optional<TextureViewDescriptor>& descriptor) final
    {
        if (descriptor && !isDefaultView(*descriptor, m_format, m_usage))
            return nullptr;
        NativeTextureView backing(wpe_webgpu_texture_create_view(m_backing.get()), wpe_webgpu_texture_view_release);
        if (!backing)
            return nullptr;
        auto view = adoptRef(*new WPEWebGPUTextureView(WTF::move(backing)));
        if (descriptor)
            view->setLabel(String { descriptor->label });
        return view;
    }

    void destroy() final { wpe_webgpu_texture_destroy(m_backing.get()); }
    void undestroy() final { WTFLogAlways("WPE WebGPU textures cannot be restored after destruction"); }
    void setLabelInternal(const String&) final { } // WebCore retains the label.

    NativeTexture m_backing;
    TextureFormat m_format;
    TextureUsageFlags m_usage;
};

bool supportsWPEPrototypeTextureDescriptor(wpe_webgpu_device* device, const TextureDescriptor& descriptor)
{
    auto resolved = resolveDescriptor(descriptor);
    return resolved && wpe_webgpu_texture_descriptor_supported(device, &*resolved);
}

RefPtr<Texture> createWPEPrototypeTexture(wpe_webgpu_device* device, const TextureDescriptor& descriptor)
{
    auto resolved = resolveDescriptor(descriptor);
    if (!resolved)
        return nullptr;
    NativeTexture backing(wpe_webgpu_texture_create(device, &*resolved), wpe_webgpu_texture_release);
    if (!backing)
        return nullptr;
    auto texture = adoptRef(*new WPEWebGPUTexture(WTF::move(backing), descriptor.format, descriptor.usage));
    texture->setLabel(String { descriptor.label });
    return texture;
}

} // namespace WebCore::WebGPU
