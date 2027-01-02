#pragma once

#include <WebCore/WebGPUBindGroup.h>
#include <WebCore/WebGPUBindGroupLayout.h>
#include <WebCore/WebGPUBuffer.h>
#include <WebCore/WebGPUCommandBuffer.h>
#include <WebCore/WebGPUComputePipeline.h>
#include <WebCore/WebGPUDevice.h>
#include <WebCore/WebGPUPipelineLayout.h>
#include <WebCore/WebGPUQuerySet.h>
#include <WebCore/WebGPURenderBundle.h>
#include <WebCore/WebGPURenderPipeline.h>
#include <WebCore/WebGPUShaderModule.h>
#include <WebCore/WebGPUSampler.h>
#include <WebCore/WebGPUTexture.h>
#include <WebCore/WebGPUTextureView.h>
#include "WPEWebGPUNative.h"
#include <memory>
#include <wpe_webgpu_dmabuf.h>
#include <wpe_webgpu_pass.h>
#include <wtf/Expected.h>
#include <wtf/WeakHashSet.h>

namespace WebCore::WebGPU {

struct BindGroupDescriptor;
struct BindGroupLayoutDescriptor;
struct ComputePipelineDescriptor;
struct DeviceDescriptor;
struct PipelineLayoutDescriptor;
struct QuerySetDescriptor;
struct TextureDescriptor;
struct ShaderModuleDescriptor;
struct RenderPipelineDescriptor;

inline bool supportsWPEPresentTextureFormat(TextureFormat format, std::optional<TextureFormat> viewFormat)
{
    switch (format) {
    case TextureFormat::Rgba8unorm:
        return !viewFormat || *viewFormat == TextureFormat::Rgba8unormSRGB;
    case TextureFormat::Bgra8unorm:
        return !viewFormat || *viewFormat == TextureFormat::Bgra8unormSRGB;
    default:
        return false;
    }
}

template<typename Resource> using WPEResult = Expected<Ref<Resource>, WPENativeFailure>;

// Native-backed subset, usable without exposing a WebCore Device. All state
// access takes place on the owning WebGPU stream thread. Queue references can
// outlive other owners of the state but may never use a released handle.
class WPEPrototypeDeviceState final : public RefCounted<WPEPrototypeDeviceState> {
public:
    using NativeDevice = std::unique_ptr<wpe_webgpu_device, decltype(&wpe_webgpu_device_destroy)>;
    using ErrorCallback = CompletionHandler<void(bool, std::optional<Error>&&)>;
    using LostCallback = CompletionHandler<void(DeviceLostReason)>;

    explicit WPEPrototypeDeviceState(NativeDevice&&);
    ~WPEPrototypeDeviceState();

    wpe_webgpu_device* native() const { return m_native.get(); }
    void lose(DeviceLostReason);
    bool waitForQueue();
    RefPtr<Buffer> createBuffer(const BufferDescriptor&);
    RefPtr<Texture> createTexture(const TextureDescriptor&);
    RefPtr<Texture> createPresentTexture(uint32_t width, uint32_t height, TextureUsageFlags, TextureFormat, std::optional<TextureFormat> viewFormat = std::nullopt);
    bool isPresentTextureLive(const Texture&) const;
    bool exportSubmittedFrame(Texture&, wpe_webgpu_dmabuf_frame&);
    bool ownsBuffer(const Buffer& buffer) const { return m_buffers.contains(buffer); }
    wpe_webgpu_buffer* nativeBuffer(const Buffer&) const;
    wpe_webgpu_texture* nativeTexture(const Texture&) const;
    wpe_webgpu_texture_view* nativeView(const TextureView&) const;
    // The default view, which the texture keeps.
    wpe_webgpu_texture_view* nativeView(const Texture&) const;
    wpe_webgpu_sampler* nativeSampler(const Sampler&) const;
    RefPtr<Sampler> createSampler(const SamplerDescriptor&);
    wpe_webgpu_shader_module* nativeShader(const ShaderModule&) const;
    wpe_webgpu_render_pipeline* nativePipeline(const RenderPipeline&) const;
    wpe_webgpu_compute_pipeline* nativePipeline(const ComputePipeline&) const;
    wpe_webgpu_render_bundle* nativeBundle(const RenderBundle&) const;
    wpe_webgpu_query_set* nativeQuerySet(const QuerySet&) const;
    // The caller reports the failure of these.
    WPEResult<ShaderModule> createShaderModule(const ShaderModuleDescriptor&);
    WPEResult<RenderPipeline> createRenderPipeline(const RenderPipelineDescriptor&);
    WPEResult<ComputePipeline> createComputePipeline(const ComputePipelineDescriptor&);
    // A null handle gives an invalid bundle.
    Ref<RenderBundle> adoptRenderBundle(wpe_webgpu_render_bundle*);
    // Reports a failure, and then returns an invalid query set.
    Ref<QuerySet> createQuerySet(const QuerySetDescriptor&);
    RefPtr<BindGroupLayout> createBindGroupLayout(const BindGroupLayoutDescriptor&);
    // A null handle gives an invalid layout.
    Ref<BindGroupLayout> adoptBindGroupLayout(wpe_webgpu_bind_group_layout*);
    bool isValidBindGroupLayout(const BindGroupLayout&) const;
    wpe_webgpu_bind_group_layout* nativeLayout(const BindGroupLayout&) const;
    RefPtr<BindGroup> createBindGroup(const BindGroupDescriptor&);
    wpe_webgpu_bind_group* nativeBindGroup(const BindGroup&) const;
    RefPtr<PipelineLayout> createPipelineLayout(const PipelineLayoutDescriptor&);
    std::optional<const wpe_webgpu_pipeline_layout*> resolvePipelineLayout(const WeakPtr<PipelineLayout>&) const;
    RefPtr<CommandBuffer> adoptCommandBuffer(wpe_webgpu_command_buffer*);
    Ref<CommandBuffer> createInvalidCommandBuffer();
    void submit(const Vector<Ref<CommandBuffer>>&);

    void pushErrorScope(ErrorFilter);
    void popErrorScope(ErrorCallback&&);
    void resolveUncapturedErrorEvent(ErrorCallback&&);
    void resolveDeviceLostPromise(LostCallback&&);
    void pauseAllErrorReporting(bool pause) { m_paused = pause; }
    void reportValidationError(const String&);
    void reportInternalError(const String&);
    void reportFailure(const WPENativeFailure&);
    void reportNativeFailure(ASCIILiteral operation) { reportFailure(takeWPENativeFailure(operation)); }

private:
    struct ErrorScope {
        ErrorFilter filter;
        std::optional<Error> error;
    };

    void reportError(ErrorFilter, Error&&);

    NativeDevice m_native;
    WeakHashSet<Buffer> m_buffers;
    WeakHashSet<Texture> m_textures;
    friend class WPEWebGPUTexture; // Registers its views.
    WeakHashSet<TextureView> m_views;
    WeakHashSet<ShaderModule> m_shaders;
    WeakHashSet<Sampler> m_samplers;
    WeakHashSet<RenderPipeline> m_pipelines;
    WeakHashSet<ComputePipeline> m_computePipelines;
    WeakHashSet<RenderBundle> m_bundles;
    WeakHashSet<QuerySet> m_querySets;
    WeakHashSet<BindGroupLayout> m_bindGroupLayouts;
    WeakHashSet<BindGroup> m_bindGroups;
    WeakHashSet<PipelineLayout> m_pipelineLayouts;
    WeakHashSet<CommandBuffer> m_commands;
    Vector<ErrorScope> m_scopes;
    std::optional<Error> m_uncapturedError;
    ErrorCallback m_uncapturedCallback;
    LostCallback m_lostCallback;
    std::optional<DeviceLostReason> m_lostReason;
    bool m_paused { false };
};

// No optional features. Explicit core limits must fit the native device defaults.
// Creates real native device state for the bounded C++ prototype only.
RefPtr<WPEPrototypeDeviceState> createWPEPrototypeDeviceState(wpe_webgpu_adapter*, const DeviceDescriptor&);

// Private compositor integration test: borrow a trusted DRM render node for the chosen adapter.
RefPtr<WPEPrototypeDeviceState> createWPEPresentDeviceState(wpe_webgpu_adapter*, int renderNodeFD);

// Opens only the selected adapter's matching render node in the GPU process.
RefPtr<WPEPrototypeDeviceState> createWPEPresentDeviceState(wpe_webgpu_adapter*, const DeviceDescriptor&);

} // namespace WebCore::WebGPU
