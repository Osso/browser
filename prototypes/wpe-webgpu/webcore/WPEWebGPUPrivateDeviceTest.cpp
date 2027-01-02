// Exercise the WebCore Device interface, not WebKit IPC or a page canvas.
#include "config.h"
#include "WPEWebGPUPrivateDevice.h"

#include <WebCore/WebGPUBufferDescriptor.h>
#include <WebCore/WebGPUCommandEncoder.h>
#include <WebCore/WebGPUCommandEncoderDescriptor.h>
#include <WebCore/WebGPUDevice.h>
#include <WebCore/WebGPUDeviceDescriptor.h>
#include <WebCore/WebGPUPipelineLayoutDescriptor.h>
#include <WebCore/WebGPUQueue.h>
#include <WebCore/WebGPURenderPipelineDescriptor.h>
#include <WebCore/WebGPUShaderModuleDescriptor.h>
#include <WebCore/WebGPUTextureDescriptor.h>
#include <WebCore/WebGPUTextureViewDescriptor.h>
#include <array>
#include <cstdio>
#include <wtf/Assertions.h>

using namespace WebCore::WebGPU;

namespace {

void checkBootstrapObjects(Device& device)
{
    // A leftover bootstrap error would invoke this callback immediately.
    bool delivered = false;
    device.resolveUncapturedErrorEvent([&](bool ok, std::optional<Error>&& error) {
        RELEASE_ASSERT(ok && error && std::holds_alternative<Ref<ValidationError>>(*error));
        delivered = true;
    });
    RELEASE_ASSERT(!delivered);
    device.queue()->submit({ device.invalidCommandBuffer() });
    RELEASE_ASSERT(delivered);

    auto expectError = [&](auto useInvalid) {
        device.pushErrorScope(ErrorFilter::Validation);
        useInvalid();
        device.popErrorScope([](bool ok, std::optional<Error>&& error) {
            RELEASE_ASSERT(ok && error && std::holds_alternative<Ref<ValidationError>>(*error));
        });
    };
    expectError([&] { device.invalidRenderPassEncoder()->draw(3, 1, 0, 0); });
    expectError([&] { device.invalidComputePassEncoder()->dispatch(1, 1, 1); });
    expectError([&] { RELEASE_ASSERT(device.invalidCommandEncoder()->finish({ })); });
    PipelineLayoutDescriptor layout { { }, Vector<Ref<BindGroupLayout>> { device.emptyBindGroupLayout() } };
    RELEASE_ASSERT(device.createPipelineLayout(layout));
}

void drawAndRead(Device& device, RenderPipeline& pipeline, Texture& target, const std::array<uint8_t, 4>& expected)
{
    BufferDescriptor readback;
    readback.size = expected.size();
    readback.usage = static_cast<BufferUsageFlags>(BufferUsage::MapRead) | static_cast<BufferUsageFlags>(BufferUsage::CopyDestination);
    auto buffer = device.createBuffer(readback);
    auto view = target.createView(std::nullopt);
    auto encoder = device.createCommandEncoder(std::nullopt);
    RELEASE_ASSERT(buffer && view && encoder);
    RenderPassDescriptor descriptor;
    descriptor.colorAttachments.append(RenderPassColorAttachment { WeakRef<TextureView> { *view }, std::nullopt, std::nullopt,
        ColorDict { 0, 0, 0, 1 }, LoadOp::Clear, StoreOp::Store });
    auto pass = encoder->beginRenderPass(descriptor);
    RELEASE_ASSERT(pass);
    pass->setPipeline(pipeline);
    pass->draw(3, 1, 0, 0);
    pass->end();
    encoder->copyTextureToBuffer({ target, 0, Origin3DDict { 2, 1, 0 } }, { { 0, std::nullopt, std::nullopt }, *buffer }, Extent3DDict { 1, 1, 1 });
    auto commands = encoder->finish({ });
    RELEASE_ASSERT(commands);
    device.queue()->submit({ *commands });
    bool mapped = false;
    buffer->mapAsync(MapMode::Read, 0, expected.size(), [&](bool ok) { mapped = ok; });
    RELEASE_ASSERT(mapped);
    buffer->getMappedRange(0, expected.size(), [&](auto bytes) { RELEASE_ASSERT(std::ranges::equal(bytes, expected)); });
    buffer->unmap();
}

} // anonymous namespace

void testWPEPrivateDevice(wpe_webgpu_adapter* adapter, const DeviceDescriptor& request)
{
    auto device = createWPEPrivateDevice(adapter, request);
    RELEASE_ASSERT(device && device->features().features() == Vector<String> { "core-features-and-limits"_s });
    RELEASE_ASSERT(device->limits().maxTextureDimension2D() == 8192 && device->limits().maxBufferSize() == 268435456);
    RELEASE_ASSERT(device->queue().ptr() == device->queue().ptr());
    checkBootstrapObjects(*device);
    auto automatic = device->createPipelineLayout({ { "autoLayout"_s }, std::nullopt });
    RELEASE_ASSERT(automatic);
    ShaderModuleDescriptor shader;
    shader.code = R"wgsl(
        @vertex fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
            let positions = array(vec2f(-1,-1), vec2f(3,-1), vec2f(-1,3));
            return vec4f(positions[i],0,1);
        }
        @fragment fn red() -> @location(0) vec4f { return vec4f(1,0,0,1); }
        @fragment fn green() -> @location(0) vec4f { return vec4f(0,1,0,1); }
    )wgsl"_s;
    auto module = device->createShaderModule(shader);
    RELEASE_ASSERT(module);
    RenderPipelineDescriptor descriptor { { { }, automatic.get() }, { { *module, "vertex"_s, { } }, { } }, std::nullopt, std::nullopt, std::nullopt,
        FragmentState { { *module, "red"_s, { } }, { ColorTargetState { TextureFormat::Bgra8unorm, std::nullopt } } } };
    TextureDescriptor image;
    image.format = TextureFormat::Bgra8unorm;
    image.size = Extent3DDict { 4, 2, 1 };
    image.usage = { TextureUsage::RenderAttachment, TextureUsage::CopySource };
    auto target = device->createTexture(image);
    RELEASE_ASSERT(target);
    auto checkFragment = [&](String entry, const std::array<uint8_t, 4>& bgra) {
        descriptor.fragment->entryPoint = WTF::move(entry);
        RefPtr<RenderPipeline> pipeline;
        device->createRenderPipelineAsync(descriptor, [&](RefPtr<RenderPipeline>&& result, String&& error) {
            RELEASE_ASSERT(error.isEmpty());
            pipeline = WTF::move(result);
        });
        RELEASE_ASSERT(pipeline);
        drawAndRead(*device, *pipeline, *target, bgra);
    };
    checkFragment("red"_s, { 0, 0, 255, 255 });
    checkFragment("green"_s, { 0, 255, 0, 255 });
    bool lost = false;
    device->resolveDeviceLostPromise([&](DeviceLostReason reason) { lost = reason == DeviceLostReason::Destroyed; });
    device->destroy();
    RELEASE_ASSERT(lost);
    device->pushErrorScope(ErrorFilter::Validation);
    RELEASE_ASSERT(target->createView(std::nullopt)); // The stream still needs a typed error result.
    device->popErrorScope([](bool ok, std::optional<Error>&& error) {
        RELEASE_ASSERT(ok && error && std::holds_alternative<Ref<ValidationError>>(*error));
    });
    std::puts("Private WebCore Device: read BGRA [0,0,255,255] then [0,255,0,255]; explicit device loss observed");
}
