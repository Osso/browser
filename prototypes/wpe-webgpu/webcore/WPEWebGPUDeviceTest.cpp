// Standalone, hardware-only smoke test of the bounded C++ backing; it does not
// initialize a page, enable WebGPU in WebKit, or test the RemoteDevice IPC.
#include "config.h"
#include "WPEWebGPUCommandEncoder.h"
#include "WPEWebGPUDevice.h"
#include "WPEWebGPUQueue.h"

#include <WebCore/WebGPUBindGroupLayoutDescriptor.h>
#include <WebCore/WebGPUBufferDescriptor.h>
#include <WebCore/WebGPUComputePassEncoder.h>
#include <WebCore/WebGPURenderPassEncoder.h>
#include <WebCore/WebGPUCommandBufferDescriptor.h>
#include <WebCore/WebGPUCommandEncoder.h>
#include <WebCore/WebGPUDeviceDescriptor.h>
#include <WebCore/WebGPUTextureDescriptor.h>
#include <WebCore/WebGPUTextureView.h>
#include <WebCore/WebGPUTextureViewDescriptor.h>
#include <array>
#include <cstdio>
#include <wtf/Assertions.h>
#include <wtf/MainThread.h>

using namespace WebCore::WebGPU;

void testWPEPrototypeShaderModule(wpe_webgpu_device*);
void testWPEPrototypePipeline(wpe_webgpu_device*);
void testWPEPrototypePipelineDescriptor(WPEPrototypeDeviceState&);
void testWPEPrototypeBindGroupLayouts(WPEPrototypeDeviceState&, WPEPrototypeDeviceState&);
void testWPEPrivateDevice(wpe_webgpu_adapter*, const DeviceDescriptor&);
void testWPEPrototypeRenderPass(WPEPrototypeDeviceState&, Queue&);
void testWPEPrototypeTexture(wpe_webgpu_device*);
void testWPEPrototypeTextureCopy(WPEPrototypeDeviceState&, Queue&);

static void expectValidationError(WPEPrototypeDeviceState& state)
{
    state.popErrorScope([](bool success, std::optional<Error>&& error) {
        RELEASE_ASSERT(success && error && std::holds_alternative<Ref<ValidationError>>(*error));
    });
}

// Mirror RemoteDeviceProxy's startup order. Error objects must survive use and
// destruction without doing GPU work or leaving a validation error at startup.
static void testDeviceBootstrap(WPEPrototypeDeviceState& state, Queue& queue)
{
    state.pushErrorScope(ErrorFilter::Validation);
    state.pauseAllErrorReporting(true);
    auto encoder = createWPEPrototypeCommandEncoder(state);
    RELEASE_ASSERT(encoder);
    auto render = encoder->beginRenderPass({ });
    auto compute = encoder->beginComputePass(std::nullopt);
    auto commands = encoder->finish({ });
    auto empty = state.createBindGroupLayout({ });
    RELEASE_ASSERT(render && compute && commands && empty && state.isValidBindGroupLayout(*empty));
    render->end();
    compute->end();
    queue.submit({ *commands });
    state.pauseAllErrorReporting(false);
    state.popErrorScope([](bool ok, std::optional<Error>&& error) { RELEASE_ASSERT(ok && !error); });

    state.pushErrorScope(ErrorFilter::Validation);
    render->draw(3, 1, 0, 0);
    expectValidationError(state);
    state.pushErrorScope(ErrorFilter::Validation);
    compute->dispatch(1, 1, 1);
    expectValidationError(state);
    state.pushErrorScope(ErrorFilter::Validation);
    queue.submit({ *commands });
    expectValidationError(state);
}

static void testCommandCopy(WPEPrototypeDeviceState& state, Queue& queue, Buffer& destination)
{
    BufferDescriptor descriptor;
    descriptor.size = 12;
    descriptor.usage = static_cast<BufferUsageFlags>(BufferUsage::CopySource) | static_cast<BufferUsageFlags>(BufferUsage::CopyDestination);
    auto source = state.createBuffer(descriptor);
    RELEASE_ASSERT(source);
    constexpr std::array<uint8_t, 12> bytes { 30, 31, 32, 33, 90, 91, 92, 93, 17, 18, 19, 20 };
    queue.writeBuffer(*source, 0, bytes, 0, std::nullopt);
    auto encoder = createWPEPrototypeCommandEncoder(state);
    RELEASE_ASSERT(encoder);
    encoder->copyBufferToBuffer(*source, 4, destination, 4, 8);
    auto command = encoder->finish({ });
    RELEASE_ASSERT(command);
    state.pushErrorScope(ErrorFilter::Validation);
    auto invalidCommands = encoder->finish({ });
    RELEASE_ASSERT(invalidCommands);
    expectValidationError(state);
    state.pushErrorScope(ErrorFilter::Validation);
    queue.submit({ *command, *invalidCommands });
    expectValidationError(state);
    destination.mapAsync(MapMode::Read, 0, 16, [](bool ok) { RELEASE_ASSERT(ok); });
    constexpr std::array<uint8_t, 16> before { 1, 2, 3, 4, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8 };
    destination.getMappedRange(0, 16, [&](auto data) { RELEASE_ASSERT(std::ranges::equal(data, before)); });
    destination.unmap();

    state.pushErrorScope(ErrorFilter::Validation);
    queue.submit({ *command, *command });
    expectValidationError(state);
    state.pushErrorScope(ErrorFilter::Validation);
    queue.submit({ *command }); // Duplicate-list rejection did not consume it.
    state.popErrorScope([](bool success, std::optional<Error>&& error) { RELEASE_ASSERT(success && !error); });
    RELEASE_ASSERT(state.waitForQueue());
    destination.mapAsync(MapMode::Read, 0, 16, [](bool success) { RELEASE_ASSERT(success); });
    constexpr std::array<uint8_t, 16> expected { 1, 2, 3, 4, 90, 91, 92, 93, 17, 18, 19, 20, 5, 6, 7, 8 };
    destination.getMappedRange(0, 16, [&](auto data) { RELEASE_ASSERT(std::ranges::equal(data, expected)); });
    destination.unmap();
    state.pushErrorScope(ErrorFilter::Validation);
    queue.submit({ *command });
    expectValidationError(state);

    auto invalid = createWPEPrototypeCommandEncoder(state);
    RELEASE_ASSERT(invalid);
    state.pushErrorScope(ErrorFilter::Validation);
    invalid->copyBufferToBuffer(*source, 3, destination, 0, 4);
    RELEASE_ASSERT(invalid->finish({ })); // Typed error buffer, not executable commands.
    expectValidationError(state);
}

int main()
{
    WTF::initializeMainThread();
    std::unique_ptr<wpe_webgpu_adapter, decltype(&wpe_webgpu_adapter_destroy)> adapter(wpe_webgpu_adapter_create(WPE_WEBGPU_POWER_DEFAULT, false), wpe_webgpu_adapter_destroy);
    RELEASE_ASSERT(adapter);

    DeviceDescriptor descriptor;
    RELEASE_ASSERT(!createWPEPrototypeDevice(adapter.get(), descriptor));
    descriptor.requiredFeatures.append(FeatureName::TimestampQuery);
    RELEASE_ASSERT(!createWPEPrototypeDeviceState(adapter.get(), descriptor));
    descriptor.requiredFeatures.clear();
    descriptor.requiredLimits.append({ "unknownLimit"_s, 1 });
    RELEASE_ASSERT(!createWPEPrototypeDeviceState(adapter.get(), descriptor));
    descriptor.requiredLimits.clear();
    descriptor.requiredLimits.append({ "maxBufferSize"_s, 256 * 1024 * 1024 + 1 });
    RELEASE_ASSERT(!createWPEPrototypeDeviceState(adapter.get(), descriptor));
    descriptor.requiredLimits.clear();
    descriptor.requiredLimits.append({ "minStorageBufferOffsetAlignment"_s, 128 });
    RELEASE_ASSERT(!createWPEPrototypeDeviceState(adapter.get(), descriptor));

    // A public-site control requested these core limits explicitly with no
    // extensions. Use that descriptor here without depending on a live site.
    descriptor.requiredLimits = {
        { "maxTextureDimension1D"_s, 8192 }, { "maxTextureDimension2D"_s, 8192 }, { "maxTextureDimension3D"_s, 2048 },
        { "maxTextureArrayLayers"_s, 256 }, { "maxBindGroups"_s, 4 }, { "maxBindGroupsPlusVertexBuffers"_s, 24 },
        { "maxBindingsPerBindGroup"_s, 1000 }, { "maxDynamicUniformBuffersPerPipelineLayout"_s, 8 }, { "maxDynamicStorageBuffersPerPipelineLayout"_s, 4 },
        { "maxSampledTexturesPerShaderStage"_s, 16 }, { "maxSamplersPerShaderStage"_s, 16 }, { "maxStorageBuffersPerShaderStage"_s, 8 },
        { "maxStorageTexturesPerShaderStage"_s, 4 }, { "maxUniformBuffersPerShaderStage"_s, 12 }, { "maxUniformBufferBindingSize"_s, 65536 },
        { "maxStorageBufferBindingSize"_s, 134217728 }, { "minUniformBufferOffsetAlignment"_s, 256 }, { "minStorageBufferOffsetAlignment"_s, 256 },
        { "maxVertexBuffers"_s, 8 }, { "maxBufferSize"_s, 268435456 }, { "maxVertexAttributes"_s, 16 }, { "maxVertexBufferArrayStride"_s, 2048 },
        { "maxInterStageShaderVariables"_s, 16 }, { "maxColorAttachments"_s, 8 }, { "maxColorAttachmentBytesPerSample"_s, 32 },
        { "maxComputeWorkgroupStorageSize"_s, 16384 }, { "maxComputeInvocationsPerWorkgroup"_s, 256 }, { "maxComputeWorkgroupSizeX"_s, 256 },
        { "maxComputeWorkgroupSizeY"_s, 256 }, { "maxComputeWorkgroupSizeZ"_s, 64 }, { "maxComputeWorkgroupsPerDimension"_s, 65535 }
    };

    testWPEPrivateDevice(adapter.get(), descriptor);
    auto state = createWPEPrototypeDeviceState(adapter.get(), descriptor);
    RELEASE_ASSERT(state);
    auto queue = createWPEPrototypeQueue(*state);
    testDeviceBootstrap(*state, queue);

    BufferDescriptor bufferDescriptor;
    bufferDescriptor.size = 16;
    bufferDescriptor.usage = static_cast<BufferUsageFlags>(BufferUsage::MapRead) | static_cast<BufferUsageFlags>(BufferUsage::CopyDestination);
    auto buffer = state->createBuffer(bufferDescriptor);
    RELEASE_ASSERT(buffer);

    std::array<uint8_t, 12> bytes { 0xff, 0xff, 0xff, 0xff, 1, 2, 3, 4, 5, 6, 7, 8 };
    queue->writeBuffer(*buffer, 8, bytes, 4, 8);
    queue->writeBufferNoCopy(*buffer, 0, bytes, 4, 4);
    queue->submit({ });
    bool completed = false;
    queue->onSubmittedWorkDone([&] { completed = true; });
    RELEASE_ASSERT(completed);

    bool mapped = false;
    buffer->mapAsync(MapMode::Read, 0, 16, [&](bool success) { mapped = success; });
    RELEASE_ASSERT(mapped);
    constexpr std::array<uint8_t, 16> expected { 1, 2, 3, 4, 0, 0, 0, 0, 1, 2, 3, 4, 5, 6, 7, 8 };
    buffer->getMappedRange(0, 16, [&](std::span<uint8_t> actual) {
        RELEASE_ASSERT(std::ranges::equal(actual, expected));
    });
    buffer->unmap();
    testCommandCopy(*state, queue, *buffer);

    state->pushErrorScope(ErrorFilter::Validation);
    state->pushErrorScope(ErrorFilter::Internal);
    queue->writeBuffer(*buffer, 0, bytes, 13, std::nullopt);
    state->popErrorScope([](bool success, std::optional<Error>&& error) {
        RELEASE_ASSERT(success && !error);
    });
    state->popErrorScope([](bool success, std::optional<Error>&& error) {
        RELEASE_ASSERT(success && error && std::holds_alternative<Ref<ValidationError>>(*error));
    });

    std::unique_ptr<wpe_webgpu_adapter, decltype(&wpe_webgpu_adapter_destroy)> otherAdapter(wpe_webgpu_adapter_create(WPE_WEBGPU_POWER_DEFAULT, false), wpe_webgpu_adapter_destroy);
    RELEASE_ASSERT(otherAdapter);
    auto otherState = createWPEPrototypeDeviceState(otherAdapter.get(), descriptor);
    RELEASE_ASSERT(otherState);
    auto otherQueue = createWPEPrototypeQueue(*otherState);
    otherState->pushErrorScope(ErrorFilter::Validation);
    otherQueue->writeBuffer(*buffer, 0, bytes, 4, 4);
    otherState->popErrorScope([](bool success, std::optional<Error>&& error) {
        RELEASE_ASSERT(success && error && std::holds_alternative<Ref<ValidationError>>(*error));
    });

    state->pushErrorScope(ErrorFilter::Validation);
    bufferDescriptor.usage = 0;
    RELEASE_ASSERT(!state->createBuffer(bufferDescriptor));
    state->popErrorScope([](bool success, std::optional<Error>&& error) {
        RELEASE_ASSERT(success && error && std::holds_alternative<Ref<ValidationError>>(*error));
    });

    testWPEPrototypeShaderModule(state->native());
    testWPEPrototypePipeline(state->native());
    testWPEPrototypePipelineDescriptor(*state);
    testWPEPrototypeBindGroupLayouts(*state, *otherState);
    testWPEPrototypeRenderPass(*state, queue);
    testWPEPrototypeTexture(state->native());
    testWPEPrototypeTextureCopy(*state, queue);
    TextureDescriptor image;
    image.size = Extent3DDict { 31, 19, 1 };
    image.format = TextureFormat::Bgra8unorm;
    image.usage = TextureUsage::RenderAttachment;
    auto texture = state->createTexture(image);
    RELEASE_ASSERT(texture && texture->createView(std::nullopt));
    state->pushErrorScope(ErrorFilter::Validation);
    image.sampleCount = 4;
    RELEASE_ASSERT(!state->createTexture(image));
    state->popErrorScope([](bool success, std::optional<Error>&& error) {
        RELEASE_ASSERT(success && error && std::holds_alternative<Ref<ValidationError>>(*error));
    });

    auto layoutBeforeLoss = otherState->createBindGroupLayout({ });
    RELEASE_ASSERT(layoutBeforeLoss && otherState->isValidBindGroupLayout(*layoutBeforeLoss));
    wpe_webgpu_device_mark_destroyed(otherState->native()); // Wrapper still owns a native handle.
    RELEASE_ASSERT(!otherState->isValidBindGroupLayout(*layoutBeforeLoss));

    bool lost = false;
    state->resolveDeviceLostPromise([&](DeviceLostReason reason) { lost = reason == DeviceLostReason::Destroyed; });
    state->lose(DeviceLostReason::Destroyed);
    RELEASE_ASSERT(lost && !state->native());
    state->pushErrorScope(ErrorFilter::Validation);
    auto invalidView = texture->createView(std::nullopt);
    RELEASE_ASSERT(invalidView && !state->nativeView(*invalidView));
    expectValidationError(*state);
    bool callbackCalled = false;
    buffer->mapAsync(MapMode::Read, 0, 16, [&](bool success) {
        RELEASE_ASSERT(!success);
        callbackCalled = true;
    });
    RELEASE_ASSERT(callbackCalled);
    completed = false;
    queue->onSubmittedWorkDone([&] { completed = true; });
    RELEASE_ASSERT(completed);
    std::puts("WPE native-backed shader, pipeline, render pass, pixel readback, queue and device checks passed");
}
