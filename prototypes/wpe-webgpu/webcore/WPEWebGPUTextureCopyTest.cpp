#include "config.h"
#include "WPEWebGPUCommandEncoder.h"
#include "WPEWebGPUDevice.h"
#include "WPEWebGPUQueue.h"
#include <WebCore/WebGPUBufferDescriptor.h>
#include <WebCore/WebGPUCommandBufferDescriptor.h>
#include <WebCore/WebGPUImageCopyBuffer.h>
#include <WebCore/WebGPUImageCopyTexture.h>
#include <WebCore/WebGPUTextureDescriptor.h>
#include <array>
#include <wtf/Assertions.h>

using namespace WebCore::WebGPU;

void testWPEPrototypeTextureCopy(WPEPrototypeDeviceState& state, Queue& queue)
{
    TextureDescriptor image;
    image.size = Extent3DDict { 3, 2, 1 };
    image.format = TextureFormat::Rgba8unorm;
    image.usage = { TextureUsage::CopyDestination, TextureUsage::CopySource };
    auto texture = state.createTexture(image);
    RELEASE_ASSERT(texture);
    ImageCopyTexture whole { *texture, 0, std::nullopt };
    // Two tightly packed rows. The first four source bytes are not image data.
    std::array<uint8_t, 28> upload { 240, 241, 242, 243, 1, 2, 3, 255, 4, 5, 6, 255, 7, 8, 9, 255,
        10, 11, 12, 255, 13, 14, 15, 255, 16, 17, 18, 255 };
    queue.writeTexture(whole, std::span<const uint8_t> { upload }, { 4, 12, 2 }, image.size);
    ImageCopyTexture corner { *texture, 0, Origin3DDict { 2, 0, 0 } };
    std::array<uint8_t, 4> replacement { 37, 70, 9, 200 };
    const Extent3D one = Extent3DDict { 1, 1, 1 };
    queue.writeTexture(corner, std::span<uint8_t> { replacement }, { }, one);

    BufferDescriptor readback;
    readback.size = 16;
    readback.usage = static_cast<BufferUsageFlags>(BufferUsage::MapRead) | static_cast<BufferUsageFlags>(BufferUsage::CopyDestination);
    auto buffer = state.createBuffer(readback);
    RELEASE_ASSERT(buffer);
    auto encoder = createWPEPrototypeCommandEncoder(state);
    RELEASE_ASSERT(encoder);
    ImageCopyTexture bottomCenter { *texture, 0, Origin3DDict { 1, 1, 0 } };
    encoder->copyTextureToBuffer(bottomCenter, { { 4, std::nullopt, std::nullopt }, *buffer }, one);
    // Copy raw bytes from a linear texture into an sRGB texture at a different
    // origin, then read the changed texel and its untouched neighbor.
    image.format = TextureFormat::Rgba8unormSRGB;
    auto copied = state.createTexture(image);
    RELEASE_ASSERT(copied);
    ImageCopyTexture moved { *copied, 0, Origin3DDict { 1, 0, 0 } };
    encoder->copyTextureToTexture(corner, moved, one);
    encoder->copyTextureToBuffer(moved, { { 8, std::nullopt, std::nullopt }, *buffer }, one);
    encoder->copyTextureToBuffer({ *copied, 0, Origin3DDict { 0, 0, 0 } }, { { 12, std::nullopt, std::nullopt }, *buffer }, one);
    auto commands = encoder->finish({ });
    RELEASE_ASSERT(commands);
    queue.submit({ *commands });
    buffer->mapAsync(MapMode::Read, 0, 16, [](bool ok) { RELEASE_ASSERT(ok); });
    constexpr std::array<uint8_t, 16> expected { 0, 0, 0, 0, 13, 14, 15, 255, 37, 70, 9, 200, 0, 0, 0, 0 };
    buffer->getMappedRange(0, 16, [&](auto data) { RELEASE_ASSERT(std::ranges::equal(data, expected)); });
    buffer->unmap();
}
