#include "config.h"
#include "WPEWebGPUDevice.h"

#include "WPEWebGPUBuffer.h"
#include <WebCore/WebGPUBufferDescriptor.h>
#include <WebCore/WebGPUDeviceDescriptor.h>
#include <glib.h>
#include <wtf/text/CString.h>
#include <wtf/text/MakeString.h>

namespace WebCore::WebGPU {

namespace {

class WPEPrototypeCommandBuffer final : public CommandBuffer {
public:
    explicit WPEPrototypeCommandBuffer(wpe_webgpu_command_buffer* commands)
        : m_commands(commands, wpe_webgpu_command_buffer_release)
    {
    }

    wpe_webgpu_command_buffer* native() const { return m_commands.get(); }

private:
    void setLabelInternal(const String&) final { } // CommandBuffer retains the label.
    std::unique_ptr<wpe_webgpu_command_buffer, decltype(&wpe_webgpu_command_buffer_release)> m_commands;
};

class WPEPrototypeInvalidCommandBuffer final : public CommandBuffer {
private:
    void setLabelInternal(const String&) final { }
};

constexpr uint32_t queueWaitTimeoutMs = 5000;

bool supportsDefaultLimit(const String& name, uint64_t value)
{
    auto text = name.tryGetUTF8();
    if (!text)
        return false;
    auto bytes = byteCast<uint8_t>(text->span());
    return wpe_webgpu_default_limit_supports(bytes.data(), bytes.size(), value);
}

bool supportsDescriptor(const DeviceDescriptor& descriptor)
{
    for (auto feature : descriptor.requiredFeatures) {
        if (feature != FeatureName::CoreFeaturesAndLimits)
            return false;
    }

    for (const auto& limit : descriptor.requiredLimits) {
        if (!supportsDefaultLimit(limit.key, limit.value))
            return false;
    }
    return true;
}

} // anonymous namespace

WPENativeFailure takeWPENativeFailure(ASCIILiteral operation)
{
    uint32_t kind = WPE_WEBGPU_ERROR_VALIDATION;
    auto* reason = wpe_webgpu_last_error(&kind);
    if (!reason)
        return { WPENativeFailure::Kind::Validation, makeString(operation, " failed: an object is invalid, or the device is lost"_s) };
    auto message = makeString(operation, " failed: "_s, String::fromUTF8(unsafeSpan(reason)));
    switch (kind) {
    case WPE_WEBGPU_ERROR_OUT_OF_MEMORY:
        return { WPENativeFailure::Kind::OutOfMemory, WTF::move(message) };
    case WPE_WEBGPU_ERROR_INTERNAL:
        return { WPENativeFailure::Kind::Internal, WTF::move(message) };
    default:
        return { WPENativeFailure::Kind::Validation, WTF::move(message) };
    }
}

WPEPrototypeDeviceState::WPEPrototypeDeviceState(NativeDevice&& native)
    : m_native(WTF::move(native))
{
}

WPEPrototypeDeviceState::~WPEPrototypeDeviceState()
{
    // Abandoning the wrapper releases its native reference, rather than
    // explicitly destroying resources that may still own native references.
    if (m_uncapturedCallback)
        m_uncapturedCallback(false, std::nullopt);
    if (m_lostCallback)
        m_lostCallback(DeviceLostReason::Unknown);
}

void WPEPrototypeDeviceState::lose(DeviceLostReason reason)
{
    if (m_lostReason)
        return;
    m_lostReason = reason;
    // Clear WebCore staging mappings before destroying the underlying device.
    m_buffers.forEach([](Buffer& buffer) { buffer.destroy(); });
    m_buffers.clear();
    m_textures.forEach([](Texture& texture) { texture.destroy(); });
    m_textures.clear();
    m_views.clear();
    m_shaders.clear();
    m_samplers.clear();
    m_pipelines.clear();
    m_computePipelines.clear();
    m_pipelineLayouts.clear();
    m_bindGroupLayouts.clear();
    m_bindGroups.clear();
    m_bundles.clear();
    m_querySets.clear();
    m_commands.clear();
    wpe_webgpu_device_mark_destroyed(m_native.get());
    m_native.reset();
    if (auto callback = std::exchange(m_lostCallback, { }))
        callback(reason);
    if (auto callback = std::exchange(m_uncapturedCallback, { }))
        callback(false, std::nullopt);
}

bool WPEPrototypeDeviceState::waitForQueue()
{
    if (!m_native)
        return false;
    if (wpe_webgpu_device_wait_idle(m_native.get(), queueWaitTimeoutMs))
        return true;

    reportInternalError("WPE WebGPU queue completion failed or timed out"_s);
    lose(DeviceLostReason::Unknown);
    return false;
}

RefPtr<Buffer> WPEPrototypeDeviceState::createBuffer(const BufferDescriptor& descriptor)
{
    auto buffer = WPEWebGPUBuffer::create(m_native.get(), descriptor, this);
    if (!buffer) {
        reportNativeFailure("Buffer creation"_s);
        return nullptr;
    }
    m_buffers.add(*buffer);
    return buffer;
}

wpe_webgpu_buffer* WPEPrototypeDeviceState::nativeBuffer(const Buffer& buffer) const
{
    if (!m_native || !ownsBuffer(buffer))
        return nullptr;
    return static_cast<const WPEWebGPUBuffer&>(buffer).native();
}

RefPtr<CommandBuffer> WPEPrototypeDeviceState::adoptCommandBuffer(wpe_webgpu_command_buffer* commands)
{
    if (!commands)
        return nullptr;
    auto wrapper = adoptRef(*new WPEPrototypeCommandBuffer(commands));
    if (!m_native)
        return nullptr;
    m_commands.add(wrapper.get());
    return wrapper;
}

Ref<CommandBuffer> WPEPrototypeDeviceState::createInvalidCommandBuffer()
{
    // Error objects have no native commands and never enter m_commands.
    return adoptRef(*new WPEPrototypeInvalidCommandBuffer);
}

void WPEPrototypeDeviceState::submit(const Vector<Ref<CommandBuffer>>& commands)
{
    Vector<wpe_webgpu_command_buffer*> handles;
    for (auto& command : commands) {
        if (!m_commands.contains(command.get())) {
            reportValidationError("WPE WebGPU command buffer does not belong to this live device"_s);
            return;
        }
        handles.append(static_cast<const WPEPrototypeCommandBuffer&>(command.get()).native());
    }
    if (!wpe_webgpu_queue_submit(m_native.get(), handles.span().data(), handles.size()))
        reportNativeFailure("Queue submission"_s);
}

void WPEPrototypeDeviceState::pushErrorScope(ErrorFilter filter)
{
    m_scopes.append({ filter, std::nullopt });
}

void WPEPrototypeDeviceState::popErrorScope(ErrorCallback&& callback)
{
    if (m_scopes.isEmpty()) {
        callback(false, std::nullopt);
        return;
    }
    auto scope = m_scopes.takeLast();
    callback(true, WTF::move(scope.error));
}

void WPEPrototypeDeviceState::resolveUncapturedErrorEvent(ErrorCallback&& callback)
{
    if (m_uncapturedError) {
        auto error = std::exchange(m_uncapturedError, std::nullopt);
        callback(true, WTF::move(error));
        return;
    }
    if (m_lostReason || m_uncapturedCallback) {
        callback(false, std::nullopt);
        return;
    }
    m_uncapturedCallback = WTF::move(callback);
}

void WPEPrototypeDeviceState::resolveDeviceLostPromise(LostCallback&& callback)
{
    if (m_lostReason) {
        callback(*m_lostReason);
        return;
    }
    if (m_lostCallback) {
        callback(DeviceLostReason::Unknown);
        return;
    }
    m_lostCallback = WTF::move(callback);
}

void WPEPrototypeDeviceState::reportValidationError(const String& message)
{
    reportError(ErrorFilter::Validation, ValidationError::create(message));
}

void WPEPrototypeDeviceState::reportInternalError(const String& message)
{
    reportError(ErrorFilter::Internal, InternalError::create(message));
}

void WPEPrototypeDeviceState::reportFailure(const WPENativeFailure& failure)
{
    switch (failure.kind) {
    case WPENativeFailure::Kind::Validation:
        return reportValidationError(failure.message);
    case WPENativeFailure::Kind::OutOfMemory:
        return reportError(ErrorFilter::OutOfMemory, OutOfMemoryError::create());
    case WPENativeFailure::Kind::Internal:
        return reportInternalError(failure.message);
    }
}

void WPEPrototypeDeviceState::reportError(ErrorFilter filter, Error&& error)
{
    if (m_paused)
        return;
    if (g_strcmp0(g_getenv("WPE_WEBGPU_PROBE_CONSOLE"), "1") == 0) {
        // A failing animation can repeat a validation error every frame.
        static thread_local unsigned reported = 0;
        if (reported < 20) {
            ++reported;
            WTF::switchOn(error, [](const Ref<OutOfMemoryError>&) { g_printerr("WPE WebGPU allocation failed\n"); },
                [](const auto& failure) { g_printerr("WPE WebGPU error: %s\n", failure->message().utf8().data()); });
        }
    }
    for (size_t index = m_scopes.size(); index; --index) {
        auto& scope = m_scopes[index - 1];
        if (scope.filter != filter)
            continue;
        if (!scope.error)
            scope.error = WTF::move(error);
        return;
    }
    if (auto callback = std::exchange(m_uncapturedCallback, { })) {
        callback(true, { WTF::move(error) });
        return;
    }
    if (!m_uncapturedError)
        m_uncapturedError = WTF::move(error);
}

RefPtr<WPEPrototypeDeviceState> createWPEPrototypeDeviceState(wpe_webgpu_adapter* adapter, const DeviceDescriptor& descriptor)
{
    if (!adapter || !supportsDescriptor(descriptor))
        return nullptr;

    WPEPrototypeDeviceState::NativeDevice native(wpe_webgpu_device_create(adapter), wpe_webgpu_device_destroy);
    if (!native)
        return nullptr;
    return adoptRef(*new WPEPrototypeDeviceState(WTF::move(native)));
}

RefPtr<WPEPrototypeDeviceState> createWPEPresentDeviceState(wpe_webgpu_adapter* adapter, int renderNodeFD)
{
    WPEPrototypeDeviceState::NativeDevice native(wpe_webgpu_dmabuf_device_create(adapter, renderNodeFD), wpe_webgpu_device_destroy);
    if (!native)
        return nullptr;
    return adoptRef(*new WPEPrototypeDeviceState(WTF::move(native)));
}

RefPtr<WPEPrototypeDeviceState> createWPEPresentDeviceState(wpe_webgpu_adapter* adapter, const DeviceDescriptor& descriptor)
{
    if (!adapter || !supportsDescriptor(descriptor))
        return nullptr;
    WPEPrototypeDeviceState::NativeDevice native(wpe_webgpu_dmabuf_device_create_for_adapter(adapter), wpe_webgpu_device_destroy);
    if (!native)
        return nullptr;
    return adoptRef(*new WPEPrototypeDeviceState(WTF::move(native)));
}

} // namespace WebCore::WebGPU
