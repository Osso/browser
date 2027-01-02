// Called by the standalone private device smoke test; requires a hardware device.
#include "config.h"
#include "WPEWebGPUCommandEncoder.h"
#include "WPEWebGPUDevice.h"
#include "WPEWebGPUQueue.h"
#include <WebCore/WebGPUBindGroupLayout.h>
#include <WebCore/WebGPUBindGroupLayoutDescriptor.h>
#include <WebCore/WebGPUBufferDescriptor.h>
#include <WebCore/WebGPUCommandBufferDescriptor.h>
#include <WebCore/WebGPUPipelineLayoutDescriptor.h>
#include <WebCore/WebGPURenderPassDescriptor.h>
#include <WebCore/WebGPURenderPipelineDescriptor.h>
#include <WebCore/WebGPUShaderModuleDescriptor.h>
#include <WebCore/WebGPUTextureDescriptor.h>
#include <WebCore/WebGPUTextureViewDescriptor.h>
#include <array>
#include <wtf/Assertions.h>
#include <wtf/text/MakeString.h>

using namespace WebCore::WebGPU;

namespace {

ShaderModuleDescriptor shaderDescriptor()
{
    ShaderModuleDescriptor descriptor;
    descriptor.code = "@vertex fn vertex(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {"
                      "let positions = array(vec2f(-1, -1), vec2f(3, -1), vec2f(-1, 3));"
                      "return vec4f(positions[i], 0, 1); }"
                      "@fragment fn red() -> @location(0) vec4f { return vec4f(1, 0, 0, 1); }"
                      "@fragment fn green() -> @location(0) vec4f { return vec4f(0, 1, 0, 1); }"_s;
    return descriptor;
}

RenderPipelineDescriptor pipelineDescriptor(ShaderModule& module)
{
    RenderPipelineDescriptor descriptor {
        { },
        { { WeakRef<ShaderModule> { module }, "vertex"_s, { } }, { } },
        std::nullopt, std::nullopt, std::nullopt,
        FragmentState { { WeakRef<ShaderModule> { module }, "green"_s, { } }, { ColorTargetState { TextureFormat::Rgba8unorm, std::nullopt, ColorWriteFlags_All } } }
    };
    descriptor.label = "Green pipeline"_s;
    return descriptor;
}

void testRejectedDescriptors(WPEPrototypeDeviceState& state, WPEPrototypeDeviceState& other, const RenderPipelineDescriptor& fixture)
{
    auto descriptor = fixture;
    descriptor.vertex.entryPoint = "missing"_s;
    auto missing = state.createRenderPipeline(descriptor);
    RELEASE_ASSERT(!missing && missing.error().kind == WPENativeFailure::Kind::Validation);
    RELEASE_ASSERT(missing.error().message.contains("missing"_s)); // The reason from wgpu.

    auto foreign = other.createShaderModule(shaderDescriptor());
    RELEASE_ASSERT(foreign);
    descriptor = fixture;
    descriptor.fragment->module = WeakRef<ShaderModule> { foreign->get() };
    RELEASE_ASSERT(!state.createRenderPipeline(descriptor));
}

void assertGreenDraw(WPEPrototypeDeviceState& state, const RenderPipeline& pipeline)
{
    TextureDescriptor image;
    image.size = Extent3DDict { 1, 1, 1 };
    image.format = TextureFormat::Rgba8unorm;
    image.usage = { TextureUsage::RenderAttachment, TextureUsage::CopySource };
    auto texture = state.createTexture(image);
    BufferDescriptor readback;
    readback.size = 4;
    readback.usage = static_cast<BufferUsageFlags>(BufferUsage::MapRead) | static_cast<BufferUsageFlags>(BufferUsage::CopyDestination);
    auto buffer = state.createBuffer(readback);
    RELEASE_ASSERT(texture && buffer);
    auto view = texture->createView(std::nullopt);
    RenderPassDescriptor descriptor;
    descriptor.colorAttachments.append(RenderPassColorAttachment { WeakRef<TextureView> { *view }, std::nullopt, std::nullopt, std::nullopt, LoadOp::Clear, StoreOp::Store });
    auto encoder = createWPEPrototypeCommandEncoder(state);
    auto pass = encoder->beginRenderPass(descriptor);
    pass->setPipeline(pipeline);
    pass->draw(3, 1, 0, 0);
    pass->end();
    encoder->copyTextureToBuffer({ *texture, 0, std::nullopt }, { { 0, std::nullopt, std::nullopt }, *buffer }, image.size);
    auto commands = encoder->finish({ });
    createWPEPrototypeQueue(state)->submit({ *commands });
    buffer->mapAsync(MapMode::Read, 0, 4, [](bool ok) { RELEASE_ASSERT(ok); });
    constexpr std::array<uint8_t, 4> expected { 0, 255, 0, 255 };
    buffer->getMappedRange(0, 4, [&](auto bytes) { RELEASE_ASSERT(std::ranges::equal(bytes, expected)); });
    buffer->unmap();
}

} // anonymous namespace

void testWPEPrototypeBindGroupLayouts(WPEPrototypeDeviceState& state, WPEPrototypeDeviceState& other)
{
    BindGroupLayoutDescriptor empty;
    empty.label = "No bindings"_s;
    auto layout = state.createBindGroupLayout(empty);
    RELEASE_ASSERT(layout && layout->label() == empty.label);
    RELEASE_ASSERT(state.isValidBindGroupLayout(*layout) && !other.isValidBindGroupLayout(*layout));

    // A fragment shader with a uniform forces automatic layout 0 to exist.
    auto source = shaderDescriptor();
    source.code = makeString(source.code, "@group(0) @binding(0) var<uniform> color: vec4f; @fragment fn uniformColor() -> @location(0) vec4f { return color; }"_s);
    auto shader = state.createShaderModule(source);
    RELEASE_ASSERT(shader);
    auto descriptor = pipelineDescriptor(shader->get());
    descriptor.fragment->entryPoint = "uniformColor"_s;
    // GPUDevice::createAutoPipelineLayout sends nullopt, not an empty vector.
    PipelineLayoutDescriptor autoDescriptor { { "autoLayout"_s }, std::nullopt };
    auto automatic = state.createPipelineLayout(autoDescriptor);
    RELEASE_ASSERT(automatic && automatic->label() == autoDescriptor.label);
    descriptor.layout = automatic.get();
    auto pipeline = state.createRenderPipeline(descriptor);
    RELEASE_ASSERT(pipeline);

    // The same label must not turn an explicit empty layout into inferred bindings.
    auto explicitDescriptor = autoDescriptor;
    explicitDescriptor.bindGroupLayouts.emplace();
    auto explicitEmpty = state.createPipelineLayout(explicitDescriptor);
    RELEASE_ASSERT(explicitEmpty);
    descriptor.layout = explicitEmpty.get();
    RELEASE_ASSERT(!state.createRenderPipeline(descriptor)); // Missing the uniform.

    BindGroupLayoutEntry uniform;
    uniform.binding = 0;
    uniform.visibility = ShaderStage::Fragment;
    uniform.buffer.emplace();
    uniform.buffer->hasDynamicOffset = true;
    uniform.buffer->minBindingSize = 32;
    BindGroupLayoutDescriptor groupDescriptor;
    groupDescriptor.entries.append(uniform);
    auto group = state.createBindGroupLayout(groupDescriptor);
    RELEASE_ASSERT(group && state.isValidBindGroupLayout(*group));
    explicitDescriptor.bindGroupLayouts->append(*group);
    auto withUniform = state.createPipelineLayout(explicitDescriptor);
    RELEASE_ASSERT(withUniform);
    descriptor.layout = withUniform.get();
    RELEASE_ASSERT(state.createRenderPipeline(descriptor));

    descriptor.layout = explicitEmpty.get();
    descriptor.fragment->entryPoint = "green"_s;
    auto green = state.createRenderPipeline(descriptor);
    RELEASE_ASSERT(green);
    assertGreenDraw(state, green->get());

    auto foreignAuto = other.createPipelineLayout(autoDescriptor);
    RELEASE_ASSERT(foreignAuto);
    descriptor.layout = foreignAuto.get();
    RELEASE_ASSERT(!state.createRenderPipeline(descriptor));

    auto first = pipeline->get().getBindGroupLayout(0);
    first->setLabel("First query"_s);
    auto second = pipeline->get().getBindGroupLayout(0);
    RELEASE_ASSERT(first.ptr() != second.ptr() && second->label().isEmpty());
    RELEASE_ASSERT(state.isValidBindGroupLayout(first) && !other.isValidBindGroupLayout(first));
    state.pushErrorScope(ErrorFilter::Validation);
    auto invalid = pipeline->get().getBindGroupLayout(0xFFFFFFFFu);
    RELEASE_ASSERT(!state.isValidBindGroupLayout(invalid));
    state.popErrorScope([](bool ok, std::optional<Error>&& error) {
        RELEASE_ASSERT(ok && error && std::holds_alternative<Ref<ValidationError>>(*error));
    });
    pipeline = makeUnexpected(WPENativeFailure { });
    RELEASE_ASSERT(state.isValidBindGroupLayout(second));
}

void testWPEPrototypePipelineDescriptor(WPEPrototypeDeviceState& state, WPEPrototypeDeviceState& other)
{
    auto shader = state.createShaderModule(shaderDescriptor());
    RELEASE_ASSERT(shader);
    auto descriptor = pipelineDescriptor(shader->get());
    testRejectedDescriptors(state, other, descriptor);

    auto pipeline = state.createRenderPipeline(descriptor);
    RELEASE_ASSERT(pipeline && pipeline->get().label() == descriptor.label);
    pipeline->get().setLabel("Renamed pipeline"_s);
    RELEASE_ASSERT(pipeline->get().label() == "Renamed pipeline"_s);

    descriptor.vertex.entryPoint = String { }; // One vertex entry, unambiguous.
    descriptor.primitive.emplace();
    descriptor.multisample.emplace();
    descriptor.fragment->targets[0]->blend.emplace();
    RELEASE_ASSERT(state.createRenderPipeline(descriptor));
    descriptor.fragment->targets[0]->format = TextureFormat::Bgra8unorm;
    RELEASE_ASSERT(state.createRenderPipeline(descriptor));

    ShaderModuleDescriptor fragmentDescriptor;
    fragmentDescriptor.code = "@fragment fn onlyFragment() -> @location(0) vec4f { return vec4f(0, 1, 0, 1); }"_s;
    auto fragment = state.createShaderModule(fragmentDescriptor);
    RELEASE_ASSERT(fragment);
    descriptor.fragment->module = WeakRef<ShaderModule> { fragment->get() };
    descriptor.fragment->entryPoint = String { };
    RELEASE_ASSERT(state.createRenderPipeline(descriptor));

    shader = makeUnexpected(WPENativeFailure { }); // Successful pipelines retain their native compiled stages.
    assertGreenDraw(state, pipeline->get());
}
