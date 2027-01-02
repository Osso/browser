#include "config.h"
#include "WPEWebGPUCommandEncoder.h"
#include "WPEWebGPUDevice.h"
#include "WPEWebGPUQueue.h"
#include <WebCore/WebGPUBufferDescriptor.h>
#include <WebCore/WebGPUCommandBufferDescriptor.h>
#include <WebCore/WebGPURenderPassDescriptor.h>
#include <WebCore/WebGPURenderPipelineDescriptor.h>
#include <WebCore/WebGPUShaderModuleDescriptor.h>
#include <WebCore/WebGPUTextureDescriptor.h>
#include <WebCore/WebGPUTextureViewDescriptor.h>
#include <array>
#include <wtf/Assertions.h>

using namespace WebCore::WebGPU;

namespace {

RefPtr<RenderPipeline> trianglePipeline(WPEPrototypeDeviceState& state)
{
    ShaderModuleDescriptor shader;
    // Only cover the left half. The right-hand sample must retain the clear color.
    shader.code = R"wgsl(
        @vertex fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
            let positions = array(vec2f(-1,-1), vec2f(0,-1), vec2f(-1,3));
            if i < 3 { return vec4f(2,2,0,1); }
            return vec4f(positions[i-3],0,1);
        }
        @fragment fn fill() -> @location(0) vec4f { return vec4f(1,0,1,1); }
    )wgsl"_s;
    auto module = state.createShaderModule(shader);
    RELEASE_ASSERT(module);
    RenderPipelineDescriptor descriptor { { }, { { module->get(), "vertex"_s, { } }, { } }, std::nullopt, std::nullopt, std::nullopt,
        FragmentState { { module->get(), "fill"_s, { } }, { ColorTargetState { TextureFormat::Rgba8unorm, std::nullopt } } } };
    auto pipeline = state.createRenderPipeline(descriptor);
    RELEASE_ASSERT(pipeline);
    return WTF::move(*pipeline);
}

RenderPassDescriptor passDescriptor(TextureView& view)
{
    RenderPassDescriptor pass;
    pass.colorAttachments.append(RenderPassColorAttachment { WeakRef<TextureView> { view }, std::nullopt, std::nullopt,
        ColorDict { 0, 1, 1, 1 }, LoadOp::Clear, StoreOp::Store });
    return pass;
}

void assertError(WPEPrototypeDeviceState& state)
{
    state.popErrorScope([](bool ok, std::optional<Error>&& error) { RELEASE_ASSERT(ok && error && std::holds_alternative<Ref<ValidationError>>(*error)); });
}

} // anonymous namespace

void testWPEPrototypeRenderPass(WPEPrototypeDeviceState& state, Queue& queue)
{
    TextureDescriptor image;
    image.size = Extent3DDict { 8, 4, 1 };
    image.format = TextureFormat::Rgba8unorm;
    image.usage = { TextureUsage::RenderAttachment, TextureUsage::CopySource };
    auto texture = state.createTexture(image);
    RELEASE_ASSERT(texture);
    auto view = texture->createView(std::nullopt);
    RELEASE_ASSERT(view);
    auto pipeline = trianglePipeline(state);
    RELEASE_ASSERT(pipeline);
    auto source = passDescriptor(*view);
    auto encoder = createWPEPrototypeCommandEncoder(state);
    RELEASE_ASSERT(encoder);
    auto pass = encoder->beginRenderPass(source);
    RELEASE_ASSERT(pass);
    pass->setPipeline(*pipeline);
    pass->draw(3, 1, 3, 0);
    pipeline = nullptr; // The pass must retain resources until end().
    pass->end();
    state.pushErrorScope(ErrorFilter::Validation);
    pass->end();
    assertError(state);

    BufferDescriptor output;
    output.size = 8;
    output.usage = static_cast<BufferUsageFlags>(BufferUsage::MapRead) | static_cast<BufferUsageFlags>(BufferUsage::CopyDestination);
    auto buffer = state.createBuffer(output);
    RELEASE_ASSERT(buffer);
    const Extent3D pixel = Extent3DDict { 1, 1, 1 };
    encoder->copyTextureToBuffer({ *texture, 0, Origin3DDict { 0, 2, 0 } }, { { 0, std::nullopt, std::nullopt }, *buffer }, pixel);
    encoder->copyTextureToBuffer({ *texture, 0, Origin3DDict { 7, 2, 0 } }, { { 4, std::nullopt, std::nullopt }, *buffer }, pixel);
    auto commands = encoder->finish({ });
    RELEASE_ASSERT(commands);
    queue.submit({ *commands });
    buffer->mapAsync(MapMode::Read, 0, 8, [](bool ok) { RELEASE_ASSERT(ok); });
    constexpr std::array<uint8_t, 8> expected { 255, 0, 255, 255, 0, 255, 255, 255 };
    buffer->getMappedRange(0, 8, [&](auto bytes) { RELEASE_ASSERT(std::ranges::equal(bytes, expected)); });
    buffer->unmap();

    auto clearEncoder = createWPEPrototypeCommandEncoder(state);
    auto clearOnly = clearEncoder->beginRenderPass(source);
    RELEASE_ASSERT(clearOnly);
    clearOnly->end();
    clearEncoder->copyTextureToBuffer({ *texture, 0, Origin3DDict { 0, 2, 0 } }, { { 0, std::nullopt, std::nullopt }, *buffer }, pixel);
    auto clearCommands = clearEncoder->finish({ });
    RELEASE_ASSERT(clearCommands);
    queue.submit({ *clearCommands });
    buffer->mapAsync(MapMode::Read, 0, 8, [](bool ok) { RELEASE_ASSERT(ok); });
    constexpr std::array<uint8_t, 8> cleared { 0, 255, 255, 255, 0, 255, 255, 255 };
    buffer->getMappedRange(0, 8, [&](auto bytes) { RELEASE_ASSERT(std::ranges::equal(bytes, cleared)); });
    buffer->unmap();

    auto abandonedEncoder = createWPEPrototypeCommandEncoder(state);
    {
        auto abandoned = abandonedEncoder->beginRenderPass(source);
        RELEASE_ASSERT(abandoned);
    }
    state.pushErrorScope(ErrorFilter::Validation);
    auto abandonedCommands = abandonedEncoder->finish({ });
    RELEASE_ASSERT(abandonedCommands);
    assertError(state);
    state.pushErrorScope(ErrorFilter::Validation);
    queue.submit({ *abandonedCommands });
    assertError(state);
    auto unfinished = createWPEPrototypeCommandEncoder(state);
    auto openPass = unfinished->beginRenderPass(source);
    RELEASE_ASSERT(openPass);
    state.pushErrorScope(ErrorFilter::Validation);
    auto unfinishedCommands = unfinished->finish({ });
    RELEASE_ASSERT(unfinishedCommands);
    assertError(state);
    state.pushErrorScope(ErrorFilter::Validation);
    queue.submit({ *unfinishedCommands });
    assertError(state);
    openPass->end();
}
