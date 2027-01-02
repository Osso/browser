#include "config.h"
#include "WPEWebGPUTexture.h"

#include "WPEWebGPUDevice.h"
#include "WPEWebGPUStorageErrors.h"
#include <WebCore/WebGPUImageCopyTexture.h>
#include <WebCore/WebGPUImageDataLayout.h>
#include <WebCore/WebGPUTextureDescriptor.h>
#include <WebCore/WebGPUTextureViewDescriptor.h>
#include <wtf/Assertions.h>

namespace WebCore::WebGPU {

std::optional<wpe_webgpu_extent> nativeExtent(const Extent3D& extent)
{
    return WTF::switchOn(extent, [](const Vector<IntegerCoordinate>& coordinates) -> std::optional<wpe_webgpu_extent> {
        if (coordinates.isEmpty() || coordinates.size() > 3)
            return std::nullopt;
        return wpe_webgpu_extent { coordinates[0], coordinates.size() > 1 ? coordinates[1] : 1, coordinates.size() > 2 ? coordinates[2] : 1 };
    }, [](const Extent3DDict& dimensions) -> std::optional<wpe_webgpu_extent> {
        return wpe_webgpu_extent { dimensions.width, dimensions.height, dimensions.depthOrArrayLayers };
    });
}

static std::optional<Origin3DDict> resolveOrigin(const Origin3D& origin)
{
    return WTF::switchOn(origin, [](const Vector<IntegerCoordinate>& coordinates) -> std::optional<Origin3DDict> {
        if (coordinates.size() > 3)
            return std::nullopt;
        return Origin3DDict { coordinates.size() ? coordinates[0] : 0, coordinates.size() > 1 ? coordinates[1] : 0, coordinates.size() > 2 ? coordinates[2] : 0 };
    }, [](const Origin3DDict& coordinates) -> std::optional<Origin3DDict> {
        return coordinates;
    });
}

std::optional<wpe_webgpu_texture_copy> nativeTextureCopy(const WPEPrototypeDeviceState& state, const ImageCopyTexture& copy)
{
    auto origin = copy.origin ? resolveOrigin(*copy.origin) : Origin3DDict { };
    if (!origin)
        return std::nullopt;
    return wpe_webgpu_texture_copy { state.nativeTexture(copy.texture.get()), copy.mipLevel, origin->x, origin->y, origin->z, wpeNative(copy.aspect) };
}

wpe_webgpu_buffer_layout nativeBufferLayout(const ImageDataLayout& layout)
{
    return { layout.offset, wpeNative(layout.bytesPerRow), wpeNative(layout.rowsPerImage) };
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
    WPEWebGPUTexture(NativeTexture&& backing, WPEPrototypeDeviceState& owner)
        : m_backing(WTF::move(backing))
        , m_owner(owner)
    {
    }

    wpe_webgpu_texture* native() const { return m_backing.get(); }

    wpe_webgpu_texture_view* defaultView() const
    {
        if (!m_defaultView)
            m_defaultView = createNativeView({ });
        return m_defaultView.get();
    }

private:
    NativeTextureView createNativeView(const TextureViewDescriptor& descriptor) const
    {
        wpe_webgpu_texture_view_descriptor native {
            .format = wpeNative(descriptor.format),
            .dimension = wpeNative(descriptor.dimension),
            .usage = descriptor.usage.toRaw(),
            .aspect = wpeNative(descriptor.aspect),
            .base_mip_level = descriptor.baseMipLevel,
            .mip_level_count = wpeNative(descriptor.mipLevelCount),
            .base_array_layer = descriptor.baseArrayLayer,
            .array_layer_count = wpeNative(descriptor.arrayLayerCount),
        };
        return { wpe_webgpu_texture_create_view(m_backing.get(), &native), wpe_webgpu_texture_view_release };
    }

    RefPtr<TextureView> createView(const std::optional<TextureViewDescriptor>& descriptor) final
    {
        auto backing = createNativeView(descriptor.value_or(TextureViewDescriptor { }));
        if (!backing) {
            m_owner->reportNativeFailure("Texture view creation"_s);
            return createWPEInvalidTextureView(descriptor);
        }
        auto view = adoptRef(*new WPEWebGPUTextureView(WTF::move(backing)));
        m_owner->m_views.add(view.get());
        if (descriptor)
            view->setLabel(String { descriptor->label });
        return view;
    }

    void destroy() final { wpe_webgpu_texture_destroy(m_backing.get()); }
    void undestroy() final { WTFLogAlways("WPE WebGPU textures cannot be restored after destruction"); }
    void setLabelInternal(const String&) final { } // WebCore retains the label.

    NativeTexture m_backing;
    mutable NativeTextureView m_defaultView { nullptr, wpe_webgpu_texture_view_release };
    const Ref<WPEPrototypeDeviceState> m_owner;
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

wpe_webgpu_texture_view* WPEPrototypeDeviceState::nativeView(const Texture& texture) const
{
    if (!native() || !m_textures.contains(texture))
        return nullptr;
    return static_cast<const WPEWebGPUTexture&>(texture).defaultView();
}

RefPtr<Texture> WPEPrototypeDeviceState::createTexture(const TextureDescriptor& descriptor)
{
    auto size = nativeExtent(descriptor.size);
    if (!size) {
        reportValidationError("Texture creation failed: the size needs one to three numbers"_s);
        return nullptr;
    }
    auto viewFormats = descriptor.viewFormats.map([](auto format) { return wpeNative(format); });
    wpe_webgpu_texture_descriptor resolved {
        .size = *size,
        .mip_level_count = descriptor.mipLevelCount,
        .sample_count = descriptor.sampleCount,
        .dimension = wpeNative(descriptor.dimension),
        .format = wpeNative(descriptor.format),
        .usage = descriptor.usage.toRaw(),
        .view_formats = viewFormats.span().data(),
        .view_format_count = viewFormats.size(),
    };
    NativeTexture backing(wpe_webgpu_texture_create(native(), &resolved), wpe_webgpu_texture_release);
    if (!backing) {
        reportNativeFailure("Texture creation"_s);
        return nullptr;
    }
    auto texture = adoptRef(*new WPEWebGPUTexture(WTF::move(backing), *this));
    texture->setLabel(String { descriptor.label });
    m_textures.add(texture.get());
    return texture;
}

RefPtr<Texture> WPEPrototypeDeviceState::createPresentTexture(uint32_t width, uint32_t height, TextureUsageFlags usage, TextureFormat format, std::optional<TextureFormat> viewFormat)
{
    NativeTexture backing(wpe_webgpu_dmabuf_texture_create(native(), width, height, usage.toRaw(), wpeNative(format), wpeNative(viewFormat)), wpe_webgpu_texture_release);
    if (!backing)
        return nullptr;
    auto texture = adoptRef(*new WPEWebGPUTexture(WTF::move(backing), *this));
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

} // namespace WebCore::WebGPU
