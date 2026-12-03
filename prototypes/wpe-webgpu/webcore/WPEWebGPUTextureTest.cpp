// Called by the standalone device smoke test; requires a real hardware device.
#include "config.h"
#include "WPEWebGPUTexture.h"

#include <WebCore/WebGPUTextureDescriptor.h>
#include <WebCore/WebGPUTextureView.h>
#include <WebCore/WebGPUTextureViewDescriptor.h>
#include <limits>
#include <wtf/Assertions.h>

using namespace WebCore::WebGPU;

static TextureDescriptor rgbaDescriptor()
{
    TextureDescriptor descriptor;
    descriptor.label = "RGBA texture"_s;
    descriptor.size = Extent3DDict { 16, 8, 1 };
    descriptor.format = TextureFormat::Rgba8unorm;
    descriptor.usage = { TextureUsage::CopySource, TextureUsage::CopyDestination, TextureUsage::TextureBinding, TextureUsage::RenderAttachment };
    return descriptor;
}

static void assertRejected(wpe_webgpu_device* device, const TextureDescriptor& descriptor)
{
    RELEASE_ASSERT(!supportsWPEPrototypeTextureDescriptor(device, descriptor));
    RELEASE_ASSERT(!createWPEPrototypeTexture(device, descriptor));
}

static void testTextureDescriptors(wpe_webgpu_device* device)
{
    auto descriptor = rgbaDescriptor();
    assertRejected(nullptr, descriptor);
    RELEASE_ASSERT(supportsWPEPrototypeTextureDescriptor(device, descriptor));
    for (auto extent : { Vector<IntegerCoordinate> { 16 }, Vector<IntegerCoordinate> { 16, 8 }, Vector<IntegerCoordinate> { 16, 8, 1 } }) {
        descriptor.size = WTF::move(extent);
        RELEASE_ASSERT(supportsWPEPrototypeTextureDescriptor(device, descriptor));
        RELEASE_ASSERT(createWPEPrototypeTexture(device, descriptor));
    }
    for (auto extent : { Vector<IntegerCoordinate> { }, Vector<IntegerCoordinate> { 0 }, Vector<IntegerCoordinate> { 16, 0 }, Vector<IntegerCoordinate> { 16, 8, 0 }, Vector<IntegerCoordinate> { 16, 8, 2 }, Vector<IntegerCoordinate> { 16, 8, 1, 1 } }) {
        descriptor.size = WTF::move(extent);
        assertRejected(device, descriptor);
    }

    descriptor = rgbaDescriptor();
    descriptor.size = Extent3DDict { 16, 8, 0 };
    assertRejected(device, descriptor);
    descriptor.size = Extent3DDict { std::numeric_limits<IntegerCoordinate>::max(), 1, 1 };
    assertRejected(device, descriptor);
    descriptor.size = Extent3DDict { 1, std::numeric_limits<IntegerCoordinate>::max(), 1 };
    assertRejected(device, descriptor);
    descriptor = rgbaDescriptor();
    descriptor.dimension = TextureDimension::_1d;
    assertRejected(device, descriptor);
    descriptor.dimension = TextureDimension::_3d;
    assertRejected(device, descriptor);
    descriptor = rgbaDescriptor();
    descriptor.mipLevelCount = 2;
    assertRejected(device, descriptor);
    descriptor.mipLevelCount = 0;
    assertRejected(device, descriptor);
    descriptor = rgbaDescriptor();
    descriptor.sampleCount = 4;
    assertRejected(device, descriptor);
    descriptor.sampleCount = 0;
    assertRejected(device, descriptor);
    descriptor = rgbaDescriptor();
    descriptor.format = TextureFormat::Bgra8unormSRGB;
    assertRejected(device, descriptor);
    descriptor.format = TextureFormat::Depth24plus;
    assertRejected(device, descriptor);
    descriptor = rgbaDescriptor();
    descriptor.viewFormats.append(TextureFormat::Rgba8unormSRGB);
    assertRejected(device, descriptor);
    descriptor = rgbaDescriptor();
    descriptor.usage = { };
    assertRejected(device, descriptor);
    descriptor.usage = { TextureUsage::CopySource, TextureUsage::StorageBinding };
    assertRejected(device, descriptor);
    descriptor.usage = { TextureUsage::RenderAttachment, TextureUsage::Transient };
    assertRejected(device, descriptor);
    descriptor.usage = TextureUsageFlags::fromRaw(0x80);
    assertRejected(device, descriptor);
}

static void testViewDescriptors(Texture& texture, const TextureDescriptor& descriptor)
{
    RELEASE_ASSERT(texture.createView(std::nullopt));
    RELEASE_ASSERT(texture.createView(TextureViewDescriptor { }));
    TextureViewDescriptor viewDescriptor;
    viewDescriptor.label = "explicit default view"_s;
    viewDescriptor.format = descriptor.format;
    viewDescriptor.dimension = TextureViewDimension::_2d;
    viewDescriptor.usage = descriptor.usage;
    viewDescriptor.mipLevelCount = 1;
    viewDescriptor.arrayLayerCount = 1;
    auto view = texture.createView(viewDescriptor);
    RELEASE_ASSERT(view && view->label() == viewDescriptor.label);

    viewDescriptor = { };
    viewDescriptor.format = descriptor.format == TextureFormat::Rgba8unormSRGB ? TextureFormat::Rgba8unorm : TextureFormat::Rgba8unormSRGB;
    RELEASE_ASSERT(!texture.createView(viewDescriptor));
    viewDescriptor = { };
    viewDescriptor.dimension = TextureViewDimension::_2dArray;
    RELEASE_ASSERT(!texture.createView(viewDescriptor));
    viewDescriptor = { };
    viewDescriptor.usage = TextureUsage::CopySource;
    RELEASE_ASSERT(!texture.createView(viewDescriptor));
    viewDescriptor = { };
    viewDescriptor.aspect = TextureAspect::DepthOnly;
    RELEASE_ASSERT(!texture.createView(viewDescriptor));
    viewDescriptor.aspect = TextureAspect::StencilOnly;
    RELEASE_ASSERT(!texture.createView(viewDescriptor));
    viewDescriptor = { };
    viewDescriptor.baseMipLevel = 1;
    RELEASE_ASSERT(!texture.createView(viewDescriptor));
    viewDescriptor = { };
    viewDescriptor.mipLevelCount = 0;
    RELEASE_ASSERT(!texture.createView(viewDescriptor));
    viewDescriptor.mipLevelCount = 2;
    RELEASE_ASSERT(!texture.createView(viewDescriptor));
    viewDescriptor = { };
    viewDescriptor.baseArrayLayer = 1;
    RELEASE_ASSERT(!texture.createView(viewDescriptor));
    viewDescriptor = { };
    viewDescriptor.arrayLayerCount = 0;
    RELEASE_ASSERT(!texture.createView(viewDescriptor));
    viewDescriptor.arrayLayerCount = 2;
    RELEASE_ASSERT(!texture.createView(viewDescriptor));
}

void testWPEPrototypeTexture(wpe_webgpu_device* device)
{
    testTextureDescriptors(device);
    auto descriptor = rgbaDescriptor();
    for (auto format : { TextureFormat::Rgba8unorm, TextureFormat::Bgra8unorm, TextureFormat::Rgba8unormSRGB, TextureFormat::Rgba16float }) {
        descriptor.format = format;
        RELEASE_ASSERT(supportsWPEPrototypeTextureDescriptor(device, descriptor));
        auto texture = createWPEPrototypeTexture(device, descriptor);
        RELEASE_ASSERT(texture && texture->label() == descriptor.label);
        testViewDescriptors(*texture, descriptor);

        auto view = texture->createView(std::nullopt);
        RELEASE_ASSERT(view);
        texture->destroy();
        texture->destroy();
        RELEASE_ASSERT(!texture->createView(std::nullopt));
        texture->undestroy();
        RELEASE_ASSERT(!texture->createView(std::nullopt));
        texture = nullptr;
        view = nullptr;

        // Release without explicit destroy, in both ownership orders.
        texture = createWPEPrototypeTexture(device, descriptor);
        RELEASE_ASSERT(texture);
        view = texture->createView(std::nullopt);
        RELEASE_ASSERT(view);
        view = nullptr;
        view = texture->createView(std::nullopt);
        RELEASE_ASSERT(view);
        texture = nullptr;
        view->setLabel("surviving view"_s);
        RELEASE_ASSERT(view->label() == "surviving view"_s);
        view = nullptr;
    }
}
