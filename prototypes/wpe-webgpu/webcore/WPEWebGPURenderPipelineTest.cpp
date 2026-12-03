// Called by the standalone private device smoke test; requires a hardware device.
#include "config.h"
#include "WPEWebGPURenderPipeline.h"

#include "WPEWebGPUDevice.h"
#include "WPEWebGPUShaderModule.h"
#include <WebCore/WebGPUBindGroupLayout.h>
#include <WebCore/WebGPUBindGroupLayoutDescriptor.h>
#include <WebCore/WebGPUPipelineLayoutDescriptor.h>
#include <WebCore/WebGPURenderPipelineDescriptor.h>
#include <WebCore/WebGPUShaderModuleDescriptor.h>
#include <array>
#include <memory>
#include <wpe_webgpu_pipeline.h>
#include <wtf/Assertions.h>
#include <wtf/text/MakeString.h>

using namespace WebCore::WebGPU;

namespace {

class TestPipelineLayout final : public PipelineLayout {
private:
    void setLabelInternal(const String&) final { }
};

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

void testRejectedDescriptors(WPEPrototypeDeviceState& state, const RenderPipelineDescriptor& fixture)
{
    auto reject = [&](auto mutate) {
        auto descriptor = fixture;
        mutate(descriptor);
        RELEASE_ASSERT(!createWPEPrototypeRenderPipeline(state, descriptor));
    };
    auto layout = adoptRef(*new TestPipelineLayout);
    reject([&](auto& descriptor) { descriptor.layout = layout.get(); });
    reject([](auto& descriptor) { descriptor.vertex.buffers.append(VertexBufferLayout { }); });
    reject([](auto& descriptor) { descriptor.vertex.constants.append({ "override"_s, 2 }); });
    reject([](auto& descriptor) { descriptor.fragment->constants.append({ "override"_s, 2 }); });
    reject([](auto& descriptor) { descriptor.vertex.entryPoint = "missing"_s; });
    reject([](auto& descriptor) { descriptor.vertex.entryPoint = emptyString(); });
    reject([](auto& descriptor) { descriptor.fragment->entryPoint = "vertex"_s; });
    reject([](auto& descriptor) { descriptor.fragment->entryPoint = String { }; }); // Two fragment entries, ambiguous.
    reject([](auto& descriptor) { descriptor.fragment->entryPoint = emptyString(); });
    reject([](auto& descriptor) { descriptor.primitive.emplace().topology = PrimitiveTopology::LineList; });
    reject([](auto& descriptor) { descriptor.primitive.emplace().stripIndexFormat = IndexFormat::Uint16; });
    reject([](auto& descriptor) { descriptor.primitive.emplace().frontFace = FrontFace::CW; });
    reject([](auto& descriptor) { descriptor.primitive.emplace().cullMode = CullMode::Back; });
    reject([](auto& descriptor) { descriptor.primitive.emplace().unclippedDepth = true; });
    reject([](auto& descriptor) { descriptor.depthStencil.emplace(); });
    reject([](auto& descriptor) { descriptor.multisample.emplace().count = 4; });
    reject([](auto& descriptor) { descriptor.multisample.emplace().mask = 0; });
    reject([](auto& descriptor) { descriptor.multisample.emplace().alphaToCoverageEnabled = true; });
    reject([](auto& descriptor) { descriptor.fragment.reset(); });
    reject([](auto& descriptor) { descriptor.fragment->targets.clear(); });
    reject([](auto& descriptor) { descriptor.fragment->targets.append(descriptor.fragment->targets[0]); });
    reject([](auto& descriptor) { descriptor.fragment->targets[0].reset(); });
    reject([](auto& descriptor) { descriptor.fragment->targets[0]->format = TextureFormat::Depth24plus; });
    reject([](auto& descriptor) { descriptor.fragment->targets[0]->writeMask = static_cast<ColorWriteFlags>(ColorWrite::Red); });
    reject([](auto& descriptor) { descriptor.fragment->targets[0]->blend.emplace().color.dstFactor = BlendFactor::One; });
    reject([](auto& descriptor) { descriptor.fragment->targets[0]->blend.emplace().alpha.dstFactor = BlendFactor::One; });

    auto foreign = createWPEPrototypeShaderModule(state.native(), shaderDescriptor());
    RELEASE_ASSERT(foreign); // Real native shader, but not registered in this state.
    reject([&](auto& descriptor) { descriptor.vertex.module = WeakRef<ShaderModule> { *foreign }; });
    reject([&](auto& descriptor) { descriptor.fragment->module = WeakRef<ShaderModule> { *foreign }; });
    auto expired = pipelineDescriptor(*foreign);
    foreign = nullptr;
    RELEASE_ASSERT(!createWPEPrototypeRenderPipeline(state, expired));
}

template <auto release, typename T>
auto own(T* handle)
{
    RELEASE_ASSERT(handle);
    return std::unique_ptr<T, decltype(release)>(handle, release);
}

void assertGreenDraw(WPEPrototypeDeviceState& state, const RenderPipeline& pipeline)
{
    auto* native = state.nativePipeline(pipeline);
    RELEASE_ASSERT(native);
    auto* device = state.native();
    wpe_webgpu_texture_descriptor descriptor { 1, 1, 1, 1, 1, WPE_WEBGPU_TEXTURE_DIMENSION_2D, WPE_WEBGPU_TEXTURE_FORMAT_RGBA8_UNORM, WPE_WEBGPU_TEXTURE_RENDER_ATTACHMENT | WPE_WEBGPU_TEXTURE_COPY_SRC };
    auto texture = own<wpe_webgpu_texture_release>(wpe_webgpu_texture_create(device, &descriptor));
    auto view = own<wpe_webgpu_texture_view_release>(wpe_webgpu_texture_create_view(texture.get()));
    auto output = own<wpe_webgpu_buffer_release>(wpe_webgpu_buffer_create(device, 4, 1 | 8, false));
    auto encoder = own<wpe_webgpu_command_encoder_release>(wpe_webgpu_command_encoder_create(device));
    RELEASE_ASSERT(wpe_webgpu_command_encoder_draw(encoder.get(), native, view.get(), 0, 3, 0, 0, 0, 0));
    RELEASE_ASSERT(wpe_webgpu_command_encoder_copy_texture_to_buffer(encoder.get(), texture.get(), output.get(), 0, 0, 1, 1, 0, 0));
    auto commands = own<wpe_webgpu_command_buffer_release>(wpe_webgpu_command_encoder_finish(encoder.get()));
    auto* raw = commands.get();
    RELEASE_ASSERT(wpe_webgpu_queue_submit(device, &raw, 1));
    std::array<uint8_t, 4> pixel;
    RELEASE_ASSERT(wpe_webgpu_buffer_map(output.get(), WPE_WEBGPU_MAP_READ, 0, pixel.size()));
    RELEASE_ASSERT(wpe_webgpu_buffer_read_mapped(output.get(), 0, pixel.data(), pixel.size()));
    constexpr std::array<uint8_t, 4> expected { 0, 255, 0, 255 };
    RELEASE_ASSERT(pixel == expected);
    wpe_webgpu_buffer_unmap(output.get());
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
    auto descriptor = pipelineDescriptor(*shader);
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
    assertGreenDraw(state, *green);

    auto foreignAuto = other.createPipelineLayout(autoDescriptor);
    RELEASE_ASSERT(foreignAuto);
    descriptor.layout = foreignAuto.get();
    RELEASE_ASSERT(!state.createRenderPipeline(descriptor));

    auto first = pipeline->getBindGroupLayout(0);
    first->setLabel("First query"_s);
    auto second = pipeline->getBindGroupLayout(0);
    RELEASE_ASSERT(first.ptr() != second.ptr() && second->label().isEmpty());
    RELEASE_ASSERT(state.isValidBindGroupLayout(first) && !other.isValidBindGroupLayout(first));
    state.pushErrorScope(ErrorFilter::Validation);
    auto invalid = pipeline->getBindGroupLayout(0xFFFFFFFFu);
    RELEASE_ASSERT(!state.isValidBindGroupLayout(invalid));
    state.popErrorScope([](bool ok, std::optional<Error>&& error) {
        RELEASE_ASSERT(ok && error && std::holds_alternative<Ref<ValidationError>>(*error));
    });
    pipeline = nullptr;
    RELEASE_ASSERT(state.isValidBindGroupLayout(second));
}

void testWPEPrototypePipelineDescriptor(WPEPrototypeDeviceState& state)
{
    auto shader = state.createShaderModule(shaderDescriptor());
    RELEASE_ASSERT(shader);
    auto descriptor = pipelineDescriptor(*shader);
    testRejectedDescriptors(state, descriptor);

    auto pipeline = state.createRenderPipeline(descriptor);
    RELEASE_ASSERT(pipeline && pipeline->label() == descriptor.label);
    pipeline->setLabel("Renamed pipeline"_s);
    RELEASE_ASSERT(pipeline->label() == "Renamed pipeline"_s);
    auto unregistered = createWPEPrototypeRenderPipeline(state, descriptor);
    RELEASE_ASSERT(unregistered && !state.nativePipeline(*unregistered));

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
    descriptor.fragment->module = WeakRef<ShaderModule> { *fragment };
    descriptor.fragment->entryPoint = String { };
    RELEASE_ASSERT(state.createRenderPipeline(descriptor));

    shader = nullptr; // Successful pipelines retain their native compiled stages.
    assertGreenDraw(state, *pipeline);
}
