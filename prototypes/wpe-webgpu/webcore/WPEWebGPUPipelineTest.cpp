// Exercises the native shader, pipeline and command ABIs on an offscreen texture.
#include "config.h"
#include <array>
#include <memory>
#include <string_view>
#include <wpe_webgpu_pipeline.h>
#include <wtf/Assertions.h>

namespace {

template <auto release, typename T>
auto own(T* handle)
{
    RELEASE_ASSERT(handle);
    return std::unique_ptr<T, decltype(release)>(handle, release);
}

constexpr std::string_view source = R"wgsl(
@vertex fn vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    let positions = array(vec2f(-1, -1), vec2f(3, -1), vec2f(-1, 3));
    return vec4f(positions[index], 0, 1);
}
@fragment fn halves(@builtin(position) p: vec4f) -> @location(0) vec4f {
    if p.x < 2 { return vec4f(1, 0, 0, 1); }
    return vec4f(0, 0, 1, 1);
}
@fragment fn green() -> @location(0) vec4f { return vec4f(0, 1, 0, 1); }
)wgsl";

const uint8_t* bytes(std::string_view text)
{
    return reinterpret_cast<const uint8_t*>(text.data());
}

wpe_webgpu_render_pipeline* pipeline(wpe_webgpu_device* device, wpe_webgpu_shader_module* module, std::string_view fragment)
{
    constexpr std::string_view vertex = "vertex";
    return wpe_webgpu_render_pipeline_create(device, module, bytes(vertex), vertex.size(), module, bytes(fragment), fragment.size(), WPE_WEBGPU_TEXTURE_FORMAT_RGBA8_UNORM, nullptr);
}

void drawAndRead(wpe_webgpu_device* device, wpe_webgpu_texture* texture, wpe_webgpu_render_pipeline* pipeline, uint32_t vertices, std::array<uint8_t, 8> expected)
{
    auto view = own<wpe_webgpu_texture_view_release>(wpe_webgpu_texture_create_view(texture));
    // MAP_READ | COPY_DST, same usage flags as WebCore's BufferUsage.
    auto output = own<wpe_webgpu_buffer_release>(wpe_webgpu_buffer_create(device, expected.size(), 1 | 8, false));
    auto encoder = own<wpe_webgpu_command_encoder_release>(wpe_webgpu_command_encoder_create(device));
    RELEASE_ASSERT(wpe_webgpu_command_encoder_draw(encoder.get(), pipeline, view.get(), 0, vertices, 0, 0, 0, 0));
    RELEASE_ASSERT(wpe_webgpu_command_encoder_copy_texture_to_buffer(encoder.get(), texture, output.get(), 0, 1, 1, 1, 0, 0));
    RELEASE_ASSERT(wpe_webgpu_command_encoder_copy_texture_to_buffer(encoder.get(), texture, output.get(), 3, 1, 1, 1, 4, 0));
    auto commands = own<wpe_webgpu_command_buffer_release>(wpe_webgpu_command_encoder_finish(encoder.get()));
    auto* raw = commands.get();
    RELEASE_ASSERT(wpe_webgpu_queue_submit(device, &raw, 1));
    std::array<uint8_t, 8> actual;
    RELEASE_ASSERT(wpe_webgpu_buffer_map(output.get(), WPE_WEBGPU_MAP_READ, 0, actual.size()));
    RELEASE_ASSERT(wpe_webgpu_buffer_read_mapped(output.get(), 0, actual.data(), actual.size()));
    RELEASE_ASSERT(actual == expected);
    wpe_webgpu_buffer_unmap(output.get());
}

} // anonymous namespace

void testWPEPrototypePipeline(wpe_webgpu_device* device)
{
    auto shader = own<wpe_webgpu_shader_module_release>(wpe_webgpu_shader_module_create(device, bytes(source), source.size()));
    RELEASE_ASSERT(!pipeline(device, shader.get(), "missing"));
    auto halves = own<wpe_webgpu_render_pipeline_release>(pipeline(device, shader.get(), "halves"));
    auto green = own<wpe_webgpu_render_pipeline_release>(pipeline(device, shader.get(), "green"));
    shader.reset(); // Pipelines must retain their compiled stages.
    wpe_webgpu_texture_descriptor desc { 4, 2, 1, 1, 1, WPE_WEBGPU_TEXTURE_DIMENSION_2D, WPE_WEBGPU_TEXTURE_FORMAT_RGBA8_UNORM, WPE_WEBGPU_TEXTURE_RENDER_ATTACHMENT | WPE_WEBGPU_TEXTURE_COPY_SRC };
    auto texture = own<wpe_webgpu_texture_release>(wpe_webgpu_texture_create(device, &desc));
    drawAndRead(device, texture.get(), halves.get(), 3, { 255, 0, 0, 255, 0, 0, 255, 255 });
    drawAndRead(device, texture.get(), green.get(), 3, { 0, 255, 0, 255, 0, 255, 0, 255 });
    drawAndRead(device, texture.get(), halves.get(), 0, { }); // Clear alone cannot pass the color checks.
}
