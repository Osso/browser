#include "config.h"
#include "WPEWebGPUTexture.h"

#include "WPEWebGPUDevice.h"
#include "WPEWebGPUStorageErrors.h"
#include <WebCore/WebGPUImageCopyTexture.h>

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
        return Extent3DDict { coordinates[0], coordinates.size() > 1 ? coordinates[1] : 1, coordinates.size() > 2 ? coordinates[2] : 1 }; }, [](const Extent3DDict& dimensions) -> std::optional<Extent3DDict> { return dimensions; });
}

static std::optional<Origin3DDict> resolveOrigin(const Origin3D& origin)
{
    return WTF::switchOn(origin, [](const Vector<IntegerCoordinate>& coords) -> std::optional<Origin3DDict> {
        if (coords.size() > 3)
            return std::nullopt;
        return Origin3DDict { coords.size() ? coords[0] : 0, coords.size() > 1 ? coords[1] : 0, coords.size() > 2 ? coords[2] : 0 }; }, [](const Origin3DDict& coords) -> std::optional<Origin3DDict> { return coords; });
}

std::optional<WPEPrototypeTextureRegion> resolveWPEPrototypeTextureRegion(const ImageCopyTexture& copy, const Extent3D& size)
{
    auto extent = resolveExtent(size);
    auto origin = copy.origin ? resolveOrigin(*copy.origin) : Origin3DDict { };
    if (copy.mipLevel || copy.aspect != TextureAspect::All || !origin || origin->z || !extent || extent->depthOrArrayLayers != 1)
        return std::nullopt;
    return WPEPrototypeTextureRegion { origin->x, origin->y, extent->width, extent->height };
}

static std::optional<uint32_t> nativeFormat(TextureFormat format)
{
    switch (format) {
    case TextureFormat::Rgba8unorm:
        return WPE_WEBGPU_TEXTURE_FORMAT_RGBA8_UNORM;
    case TextureFormat::Bgra8unorm:
        return WPE_WEBGPU_TEXTURE_FORMAT_BGRA8_UNORM;
    case TextureFormat::Rgba8unormSRGB:
        return WPE_WEBGPU_TEXTURE_FORMAT_RGBA8_UNORM_SRGB;
    case TextureFormat::Bgra8unormSRGB:
        return WPE_WEBGPU_TEXTURE_FORMAT_BGRA8_UNORM_SRGB;
    case TextureFormat::Rgba16float:
        return WPE_WEBGPU_TEXTURE_FORMAT_RGBA16_FLOAT;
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
    // BGRA8 sRGB is supported here only as a declared canvas view format.
    if (descriptor.format == TextureFormat::Bgra8unormSRGB)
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

static bool isFullTextureView(const TextureViewDescriptor& descriptor, TextureUsageFlags usage)
{
    return descriptor.dimension.value_or(TextureViewDimension::_2d) == TextureViewDimension::_2d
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

    wpe_webgpu_texture_view* native() const { return m_backing.get(); }

private:
    void setLabelInternal(const String&) final { } // WebCore retains the label.

    NativeTextureView m_backing;
};

class WPEWebGPUTexture final : public Texture {
public:
    WPEWebGPUTexture(NativeTexture&& backing, TextureFormat format, TextureUsageFlags usage, WPEPrototypeDeviceState* owner, std::optional<TextureFormat> viewFormat = std::nullopt)
        : m_backing(WTF::move(backing))
        , m_format(format)
        , m_viewFormat(viewFormat)
        , m_usage(usage)
        , m_owner(owner)
    {
    }

    wpe_webgpu_texture* native() const { return m_backing.get(); }

private:
    RefPtr<TextureView> createView(const std::optional<TextureViewDescriptor>& descriptor) final
    {
        auto format = descriptor ? descriptor->format.value_or(m_format) : m_format;
        if ((format != m_format && format != m_viewFormat) || (descriptor && !isFullTextureView(*descriptor, m_usage)))
            return invalidView(descriptor);
        NativeTextureView backing(wpe_webgpu_texture_create_view_with_format(m_backing.get(), *nativeFormat(format)), wpe_webgpu_texture_view_release);
        if (!backing)
            return invalidView(descriptor);
        auto view = adoptRef(*new WPEWebGPUTextureView(WTF::move(backing)));
        if (m_owner)
            m_owner->m_views.add(view.get());
        if (descriptor)
            view->setLabel(String { descriptor->label });
        return view;
    }

    RefPtr<TextureView> invalidView(const std::optional<TextureViewDescriptor>& descriptor)
    {
        if (!m_owner)
            return nullptr;
        return createWPEInvalidTextureView(*m_owner, descriptor);
    }

    void destroy() final { wpe_webgpu_texture_destroy(m_backing.get()); }
    void undestroy() final { WTFLogAlways("WPE WebGPU textures cannot be restored after destruction"); }
    void setLabelInternal(const String&) final { } // WebCore retains the label.

    NativeTexture m_backing;
    TextureFormat m_format;
    std::optional<TextureFormat> m_viewFormat;
    TextureUsageFlags m_usage;
    RefPtr<WPEPrototypeDeviceState> m_owner;
};

wpe_webgpu_texture* WPEPrototypeDeviceState::nativeTexture(const Texture& texture) const
{
    if (!native() || !m_textures.contains(texture))
        return nullptr;
    return static_cast<const WPEWebGPUTexture&>(texture).native();
}

wpe_webgpu_texture_view* WPEPrototypeDeviceState::nativeView(const TextureView& view) const
{
    if (!native() || !m_views.contains(view))
        return nullptr;
    return static_cast<const WPEWebGPUTextureView&>(view).native();
}

RefPtr<Texture> WPEPrototypeDeviceState::createPresentTexture(uint32_t width, uint32_t height, TextureUsageFlags usage, TextureFormat format, std::optional<TextureFormat> viewFormat)
{
    if (!supportsWPEPresentTextureFormat(format, viewFormat))
        return nullptr;
    auto resolved = nativeFormat(format);
    auto resolvedView = viewFormat ? *nativeFormat(*viewFormat) : 0;
    NativeTexture backing(wpe_webgpu_dmabuf_texture_create_with_view_format(native(), width, height, usage.toRaw(), *resolved, resolvedView), wpe_webgpu_texture_release);
    if (!backing)
        return nullptr;
    auto texture = adoptRef(*new WPEWebGPUTexture(WTF::move(backing), format, usage, this, viewFormat));
    m_textures.add(texture.get());
    return texture;
}

bool WPEPrototypeDeviceState::isPresentTextureLive(const Texture& texture) const
{
    return wpe_webgpu_dmabuf_texture_is_live(native(), nativeTexture(texture));
}

bool WPEPrototypeDeviceState::exportSubmittedFrame(Texture& texture, wpe_webgpu_dmabuf_frame& frame)
{
    return wpe_webgpu_dmabuf_texture_export_after_render(native(), nativeTexture(texture), &frame);
}

bool supportsWPEPrototypeTextureDescriptor(wpe_webgpu_device* device, const TextureDescriptor& descriptor)
{
    auto resolved = resolveDescriptor(descriptor);
    return resolved && wpe_webgpu_texture_descriptor_supported(device, &*resolved);
}

RefPtr<Texture> createWPEPrototypeTexture(wpe_webgpu_device* device, const TextureDescriptor& descriptor, WPEPrototypeDeviceState* owner)
{
    auto resolved = resolveDescriptor(descriptor);
    if (!resolved)
        return nullptr;
    NativeTexture backing(wpe_webgpu_texture_create(device, &*resolved), wpe_webgpu_texture_release);
    if (!backing)
        return nullptr;
    auto texture = adoptRef(*new WPEWebGPUTexture(WTF::move(backing), descriptor.format, descriptor.usage, owner));
    texture->setLabel(String { descriptor.label });
    return texture;
}

} // namespace WebCore::WebGPU
