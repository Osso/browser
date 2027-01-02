// Standalone private WebCore producer. The presenter and its external harness
// are responsible for checking the actual displayed pixels, not this process.
#include "config.h"
#include "WPEWebGPUCommandEncoder.h"
#include "WPEWebGPUDevice.h"
#include "WPEWebGPUPrivateDevice.h"
#include "WPEWebGPUSurface.h"

#include <WebCore/DMABufBufferAttributes.h>
#include <WebCore/WebGPUBufferDescriptor.h>
#include <WebCore/WebGPUCanvasConfiguration.h>
#include <WebCore/WebGPUCommandBufferDescriptor.h>
#include <WebCore/WebGPUImageCopyBuffer.h>
#include <WebCore/WebGPUImageCopyTexture.h>
#include <WebCore/WebGPUQueue.h>
#include <WebCore/WebGPURenderPassDescriptor.h>
#include <WebCore/WebGPURenderPipelineDescriptor.h>
#include <WebCore/WebGPUShaderModuleDescriptor.h>
#include <WebCore/WebGPUTextureViewDescriptor.h>
#include <algorithm>
#include <array>
#include <cstdio>
#include <cstring>
#include <fcntl.h>
#include <gio/gio.h>
#include <memory>
#include <string>
#include <sys/stat.h>
#include <wpe_webgpu_dmabuf.h>
#include <wtf/MainThread.h>
#include <wtf/glib/GRefPtr.h>
#include <wtf/glib/GUniquePtr.h>
#include <wtf/unix/UnixFileDescriptor.h>

using namespace WebCore::WebGPU;

namespace {

constexpr uint32_t width = 96;
constexpr uint32_t height = 64;

bool fail(const char* message)
{
    std::fprintf(stderr, "ERROR: %s\n", message);
    return false;
}

RefPtr<RenderPipeline> quadrantPipeline(WPEPrototypeDeviceState& state, TextureFormat format)
{
    ShaderModuleDescriptor shader;
    // Same fullscreen triangle and fragment colors as dmabuf-frame/src/quadrants.wgsl.
    shader.code = R"wgsl(
        @vertex fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
            let vertices = array<vec2<f32>, 3>(
                vec2<f32>(-1.0, -1.0), vec2<f32>(3.0, -1.0), vec2<f32>(-1.0, 3.0));
            return vec4<f32>(vertices[index], 0.0, 1.0);
        }
        @fragment fn fs(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
            if position.y < 32.0 {
                if position.x < 48.0 { return vec4<f32>(1.0, 0.0, 0.0, 1.0); }
                return vec4<f32>(0.0, 1.0, 0.0, 1.0);
            }
            if position.x < 48.0 { return vec4<f32>(0.0, 0.0, 1.0, 1.0); }
            return vec4<f32>(1.0, 1.0, 0.0, 1.0);
        }
    )wgsl"_s;
    auto module = state.createShaderModule(shader);
    if (!module)
        return nullptr;
    RenderPipelineDescriptor descriptor { { }, { { module->get(), "vs"_s, { } }, { } }, std::nullopt, std::nullopt, std::nullopt,
        FragmentState { { module->get(), "fs"_s, { } }, { ColorTargetState { format, std::nullopt } } } };
    auto pipeline = state.createRenderPipeline(descriptor);
    RELEASE_ASSERT(pipeline);
    return WTF::move(*pipeline);
}

bool popSuccessfulScope(WPEPrototypeDeviceState& state)
{
    bool success = false;
    state.popErrorScope([&](bool ok, std::optional<Error>&& error) { success = ok && !error; });
    return success;
}

bool render(WPEPrototypeDeviceState& state, Queue& queue, Texture& texture, RenderPipeline* pipeline)
{
    auto view = texture.createView(std::nullopt);
    auto encoder = createWPEPrototypeCommandEncoder(state);
    if (!view || !encoder)
        return fail("frame view or command encoder creation failed");

    RenderPassDescriptor descriptor;
    descriptor.colorAttachments.append(RenderPassColorAttachment { WeakRef<TextureView> { *view }, std::nullopt, std::nullopt,
        ColorDict { 1, 0, 1, 1 }, LoadOp::Clear, StoreOp::Store });
    auto pass = encoder->beginRenderPass(descriptor);
    if (!pass)
        return fail("frame render pass creation failed");

    state.pushErrorScope(ErrorFilter::Validation);
    state.pushErrorScope(ErrorFilter::Internal);
    if (pipeline) {
        pass->setPipeline(*pipeline);
        pass->draw(3, 1, 0, 0);
    }
    pass->end();
    auto commands = encoder->finish({ });
    if (commands)
        queue.submit({ *commands });
    bool internalOK = popSuccessfulScope(state);
    bool validationOK = popSuccessfulScope(state);
    if (!commands || !internalOK || !validationOK)
        return fail("frame encoding or queue submission failed");
    return state.waitForQueue() || fail("frame submission did not complete");
}

struct ExportedFrame {
    wpe_webgpu_dmabuf_frame metadata { -1, 0, 0, 0, 0, 0, 0 };
    UnixFileDescriptor fd;
};

bool rejectsView(WPEPrototypeDeviceState& state, Texture& texture)
{
    state.pushErrorScope(ErrorFilter::Validation);
    auto view = texture.createView(std::nullopt);
    bool rejected = false;
    state.popErrorScope([&](bool ok, std::optional<Error>&& error) {
        rejected = ok && error && std::holds_alternative<Ref<ValidationError>>(*error);
    });
    return rejected && view && !state.nativeView(*view);
}

bool takeFrame(WPEPrototypeDeviceState& state, CompositorIntegration& compositor, PresentationContext& surface, Texture& texture, ExportedFrame& frame)
{
    auto attributes = compositor.takeDisplayBuffer();
    if (!attributes)
        return fail("compositor did not export the submitted frame");
    if (attributes->fds.size() != 1 || attributes->offsets.size() != 1 || attributes->strides.size() != 1 || attributes->size.isEmpty())
        return fail("compositor exported invalid single-plane DMA-BUF attributes");

    frame.fd = WTF::move(attributes->fds[0]);
    frame.metadata = { frame.fd.value(), attributes->fourcc.value,
        static_cast<uint32_t>(attributes->size.width()), static_cast<uint32_t>(attributes->size.height()),
        attributes->offsets[0], attributes->strides[0], attributes->modifier };
    int flags = fcntl(frame.fd.value(), F_GETFD);
    if (flags < 0 || !(flags & FD_CLOEXEC))
        return fail("frame export did not return a valid close-on-exec FD");

    if (compositor.takeDisplayBuffer())
        return fail("already exported texture allowed a second export");
    if (surface.getCurrentTexture(0))
        return fail("surface allocated another texture before presentation");
    if (!rejectsView(state, texture))
        return fail("already exported texture allowed another view");
    return true;
}

using Readback = std::array<uint8_t, 12>;
constexpr Readback guardedReadback { 11, 22, 33, 44, 0, 0, 0, 0, 55, 66, 77, 88 };

RefPtr<CommandBuffer> recordCenterCopy(WPEPrototypeDeviceState& state, Texture& texture, Buffer& buffer, uint64_t offset)
{
    auto encoder = createWPEPrototypeCommandEncoder(state);
    if (!encoder)
        return nullptr;
    const Extent3D pixel = Extent3DDict { 1, 1, 1 };
    encoder->copyTextureToBuffer({ texture, 0, Origin3DDict { width / 2, height / 2, 0 } }, { { offset, std::nullopt, std::nullopt }, buffer }, pixel);
    return encoder->finish({ });
}

bool verifyReadback(Buffer& buffer, const Readback& expected)
{
    bool mapped = false;
    buffer.mapAsync(MapMode::Read, 0, expected.size(), [&](bool ok) { mapped = ok; });
    if (!mapped)
        return fail("frame readback mapping failed");
    bool matches = false;
    buffer.getMappedRange(0, expected.size(), [&](auto data) {
        matches = std::ranges::equal(data, expected);
        if (!matches) {
            std::fputs("ERROR: frame readback bytes:", stderr);
            for (auto byte : data)
                std::fprintf(stderr, " %u", static_cast<unsigned>(byte));
            std::fputs("; expected:", stderr);
            for (auto byte : expected)
                std::fprintf(stderr, " %u", static_cast<unsigned>(byte));
            std::fputc('\n', stderr);
        }
    });
    buffer.unmap();
    return matches;
}

bool validateAndPresentFrame(WPEPrototypeDeviceState& state, Queue& queue, CompositorIntegration& compositor, PresentationContext& surface, Texture& texture, const std::array<uint8_t, 4>& texelBytes, ExportedFrame& frame)
{
    // Only the readback buffer receives CPU data. The exported texture is the
    // original render attachment, never a copy or upload of the mapped bytes.
    BufferDescriptor descriptor;
    descriptor.size = guardedReadback.size();
    descriptor.usage = static_cast<BufferUsageFlags>(BufferUsage::MapRead) | static_cast<BufferUsageFlags>(BufferUsage::CopyDestination);
    auto buffer = state.createBuffer(descriptor);
    if (!buffer)
        return fail("frame readback buffer creation failed");
    state.pushErrorScope(ErrorFilter::Validation);
    state.pushErrorScope(ErrorFilter::Internal);
    queue.writeBuffer(*buffer, 0, guardedReadback, 0, std::nullopt);
    auto commands = recordCenterCopy(state, texture, *buffer, 4);
    if (commands)
        queue.submit({ *commands });
    bool internalOK = popSuccessfulScope(state);
    bool validationOK = popSuccessfulScope(state);
    if (!commands || !internalOK || !validationOK || !state.waitForQueue())
        return fail("frame center copy submission failed");

    auto expected = guardedReadback;
    std::copy(texelBytes.begin(), texelBytes.end(), expected.begin() + 4);
    if (!verifyReadback(*buffer, expected))
        return false;

    // Finish a second copy targeting the trailing guard before export. Its
    // submission must be rejected after export and must leave the guard intact.
    state.pushErrorScope(ErrorFilter::Validation);
    auto pending = recordCenterCopy(state, texture, *buffer, 8);
    bool recorded = popSuccessfulScope(state);
    if (!pending || !recorded)
        return fail("pre-export pending texture copy encoding failed");
    if (!takeFrame(state, compositor, surface, texture, frame))
        return false;
    surface.present(0, true);

    state.pushErrorScope(ErrorFilter::Validation);
    queue.submit({ *pending });
    bool rejected = false;
    state.popErrorScope([&](bool ok, std::optional<Error>&& error) {
        rejected = ok && error && std::holds_alternative<Ref<ValidationError>>(*error);
    });
    if (!rejected)
        return fail("stale texture copy submission was not rejected with a validation error");
    return (state.waitForQueue() || fail("queue did not complete after rejected texture copy")) && verifyReadback(*buffer, expected);
}

bool verifyPair(const ExportedFrame& first, const ExportedFrame& second, TextureFormat format)
{
    // DRM_FORMAT_ARGB8888 (AR24) stores BGRA bytes; DRM_FORMAT_ABGR8888
    // (AB24) stores RGBA bytes on little-endian Linux.
    constexpr uint32_t ar24 = 0x34325241;
    constexpr uint32_t ab24 = 0x34324241;
    const auto expectedFourcc = format == TextureFormat::Bgra8unorm ? ar24 : ab24;
    const auto& a = first.metadata;
    const auto& b = second.metadata;
    if (a.format != expectedFourcc || b.format != expectedFourcc) {
        std::fprintf(stderr, "ERROR: exported frame fourccs %u and %u; expected %u\n", a.format, b.format, expectedFourcc);
        return false;
    }
    if (a.width != width || a.height != height || b.width != width || b.height != height
        || a.stride != b.stride || a.offset != b.offset || a.modifier != b.modifier)
        return fail("exported frames have incorrect or different geometry");

    struct stat firstStat { }, secondStat { };
    if (fstat(first.fd.value(), &firstStat) || fstat(second.fd.value(), &secondStat)) {
        std::perror("fstat DMA-BUF");
        return false;
    }
    if (firstStat.st_dev == secondStat.st_dev && firstStat.st_ino == secondStat.st_ino)
        return fail("exported frames alias the same DMA-BUF");
    return true;
}

bool presentPair(const char* program, const char* renderPath, const ExportedFrame& first, const ExportedFrame& second)
{
    // Independent open, not a duplicate of the producer's DRM file description.
    UnixFileDescriptor renderNode { open(renderPath, O_RDWR | O_CLOEXEC), UnixFileDescriptor::Adopt };
    auto firstFD = first.fd.duplicate();
    auto secondFD = second.fd.duplicate();
    if (!renderNode || !firstFD || !secondFD) {
        std::perror("prepare presenter FDs");
        return false;
    }

    // Without INHERIT_FDS, GLib closes all unrelated descriptors in the child.
    // The launcher owns these three descriptors; the producer retains its own.
    auto launcher = adoptGRef(g_subprocess_launcher_new(G_SUBPROCESS_FLAGS_NONE));
    g_subprocess_launcher_take_fd(launcher.get(), renderNode.release(), 3);
    g_subprocess_launcher_take_fd(launcher.get(), firstFD.release(), 4);
    g_subprocess_launcher_take_fd(launcher.get(), secondFD.release(), 5);

    const auto& frame = first.metadata;
    auto format = std::to_string(frame.format);
    auto frameWidth = std::to_string(frame.width);
    auto frameHeight = std::to_string(frame.height);
    auto stride = std::to_string(frame.stride);
    auto offset = std::to_string(frame.offset);
    auto modifier = std::to_string(frame.modifier);
    const char* arguments[] = { program, "3", "4", "5", format.c_str(), frameWidth.c_str(), frameHeight.c_str(), stride.c_str(), offset.c_str(), modifier.c_str(), nullptr };
    GUniqueOutPtr<GError> error;
    auto process = adoptGRef(g_subprocess_launcher_spawnv(launcher.get(), arguments, &error.outPtr()));
    if (!process) {
        std::fprintf(stderr, "ERROR: start presenter: %s\n", error->message);
        return false;
    }
    launcher = nullptr;
    if (!g_subprocess_wait_check(process.get(), nullptr, &error.outPtr())) {
        std::fprintf(stderr, "ERROR: presenter: %s\n", error->message);
        return false;
    }
    return true;
}

RefPtr<Texture> currentFrame(PresentationContext& surface)
{
    auto texture = surface.getCurrentTexture(0);
    if (!texture || surface.getCurrentTexture(0).get() != texture.get() || !texture->createView(std::nullopt)) {
        fail("surface did not return the same live current texture twice");
        return nullptr;
    }
    return texture;
}

bool verifyUnconfigured(CompositorIntegration& compositor, PresentationContext& surface)
{
    return (!surface.getCurrentTexture(0) && !compositor.takeDisplayBuffer())
        || fail("unconfigured surface returned a texture or display buffer");
}

bool verifyConfigurationReset(WPEPrototypeDeviceState& state, CompositorIntegration& compositor, PresentationContext& surface, const CanvasConfiguration& configuration)
{
    auto texture = currentFrame(surface);
    if (!texture)
        return false;
    auto incompatible = configuration;
    incompatible.format = TextureFormat::R8unorm;
    if (surface.configure(incompatible))
        return fail("surface accepted an incompatible format");
    if (!rejectsView(state, *texture))
        return fail("failed configuration did not invalidate the previous texture");
    if (!verifyUnconfigured(compositor, surface))
        return false;

    if (!surface.configure(configuration))
        return fail("surface did not recover after failed configuration");
    auto recovered = currentFrame(surface);
    if (!recovered || recovered.get() == texture.get())
        return fail("reconfigured surface did not allocate a fresh texture");
    surface.unconfigure();
    if (!rejectsView(state, *recovered))
        return fail("unconfigure did not invalidate the current texture");
    return verifyUnconfigured(compositor, surface);
}

bool producePair(const char* renderPath, const char* presenter, TextureFormat format)
{
    UnixFileDescriptor renderNode { open(renderPath, O_RDWR | O_CLOEXEC), UnixFileDescriptor::Adopt };
    if (!renderNode) {
        std::perror("open producer render node");
        return false;
    }

    std::unique_ptr<wpe_webgpu_adapter, decltype(&wpe_webgpu_adapter_destroy)> adapter(wpe_webgpu_adapter_create(WPE_WEBGPU_POWER_DEFAULT, false), wpe_webgpu_adapter_destroy);
    if (!adapter)
        return fail("hardware adapter unavailable");
    auto device = createWPEPrivatePresentDevice(adapter.get(), renderNode.value());
    auto* state = device ? wpePresentDeviceState(*device) : nullptr;
    if (!state)
        return fail("present-capable device creation failed");
    auto queue = device->queue();
    auto compositor = createWPECompositorIntegration();
    auto surface = createWPEPresentationContext(compositor);
    if (!surface || !compositor->setDrawingBufferSize(width / 2, height / 2))
        return fail("surface creation or initial size failed");
    if (!verifyUnconfigured(compositor, *surface))
        return false;

    const CanvasConfiguration configuration { *device, format, { TextureUsage::RenderAttachment, TextureUsage::CopySource }, { },
        PredefinedColorSpace::SRGB, CanvasToneMappingMode::Standard, CanvasAlphaMode::Opaque };
    if (!surface->configure(configuration))
        return fail("surface configuration failed");
    auto destroyed = currentFrame(*surface);
    if (!destroyed)
        return false;
    destroyed->destroy();
    if (surface->getCurrentTexture(0).get() != destroyed.get() || !rejectsView(*state, *destroyed))
        return fail("destroying the current texture replaced it or restored view access");
    surface->present(0, true);

    auto beforeResize = currentFrame(*surface);
    if (!beforeResize || !compositor->setDrawingBufferSize(width, height))
        return fail("configured surface resize failed");
    if (!rejectsView(*state, *beforeResize))
        return fail("resize did not invalidate the previous texture");

    auto control = currentFrame(*surface);
    auto pipeline = quadrantPipeline(*state, format);
    if (!control || control.get() == beforeResize.get() || !pipeline)
        return fail("resized frame or quadrant shader pipeline creation failed");
    ExportedFrame first, second;
    if (!render(*state, queue, *control, nullptr)
        || !validateAndPresentFrame(*state, queue, compositor, *surface, *control, { 255, 0, 255, 255 }, first))
        return false;

    auto pattern = currentFrame(*surface);
    if (!pattern || pattern.get() == control.get())
        return fail("surface did not allocate a distinct texture after presentation");
    // The visible center is yellow in both formats, but its stored red and
    // blue channels have different byte positions. Magenta is unchanged.
    const std::array<uint8_t, 4> yellow = format == TextureFormat::Bgra8unorm
        ? std::array<uint8_t, 4> { 0, 255, 255, 255 }
        : std::array<uint8_t, 4> { 255, 255, 0, 255 };
    if (!render(*state, queue, *pattern, pipeline.get())
        || !validateAndPresentFrame(*state, queue, compositor, *surface, *pattern, yellow, second)
        || !verifyPair(first, second, format))
        return false;
    if (!verifyConfigurationReset(*state, compositor, *surface, configuration))
        return false;
    std::printf("Verified surface lifecycle\n");
    std::printf("Verified exported DRM fourcc: %u\n", first.metadata.format);
    // Both textures and both exported FDs remain alive through the child's exit.
    return presentPair(presenter, renderPath, first, second);
}

} // anonymous namespace

int main(int argc, char** argv)
{
    if (argc != 6 || std::strcmp(argv[2], "--present-pair") || std::strcmp(argv[4], "--format")
        || (std::strcmp(argv[5], "rgba8") && std::strcmp(argv[5], "bgra8"))) {
        std::fprintf(stderr, "usage: WPEWebGPUFrameTest RENDER_NODE --present-pair PRESENTER --format rgba8|bgra8\n");
        return 2;
    }
    auto format = !std::strcmp(argv[5], "bgra8") ? TextureFormat::Bgra8unorm : TextureFormat::Rgba8unorm;
    WTF::initializeMainThread();
    if (!producePair(argv[1], argv[3], format))
        return 1;
    std::printf("PASS: WebCore %s center bytes and readback guards verified; stale copies rejected; two distinct frames exported; presenter exited successfully\n", argv[5]);
    return 0;
}
