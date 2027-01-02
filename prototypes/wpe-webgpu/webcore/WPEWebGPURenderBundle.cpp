#include "config.h"
#include "WPEWebGPURenderBundle.h"

#include "WPEWebGPURenderRecorder.h"
#include <WebCore/WebGPURenderBundle.h>
#include <WebCore/WebGPURenderBundleDescriptor.h>
#include <WebCore/WebGPURenderBundleEncoderDescriptor.h>

namespace WebCore::WebGPU {

namespace {

class WPEWebGPURenderBundle final : public RenderBundle {
public:
    explicit WPEWebGPURenderBundle(wpe_webgpu_render_bundle* bundle)
        : m_backing(bundle, wpe_webgpu_render_bundle_release)
    {
    }

    wpe_webgpu_render_bundle* native() const { return m_backing.get(); }

private:
    void setLabelInternal(const String&) final { } // WebCore retains the label.

    const std::unique_ptr<wpe_webgpu_render_bundle, decltype(&wpe_webgpu_render_bundle_release)> m_backing;
};

class WPEWebGPURenderBundleEncoder final : public WPEWebGPURenderRecorder<RenderBundleEncoder> {
public:
    WPEWebGPURenderBundleEncoder(WPEPrototypeDeviceState& state, NativeRenderRecorder&& recorder)
        : WPEWebGPURenderRecorder(state, WTF::move(recorder))
    {
    }

private:
    void fail(const String& message) final
    {
        if (!m_recorder) {
            m_state->reportValidationError("The render bundle encoder is invalid or finished"_s);
            return;
        }
        if (m_failure.isNull())
            m_failure = message;
    }

    RefPtr<RenderBundle> finish(const RenderBundleDescriptor& descriptor) final
    {
        auto recorder = std::exchange(m_recorder, { nullptr, wpe_webgpu_render_recorder_release });
        wpe_webgpu_render_bundle* native = nullptr;
        if (!m_failure.isNull())
            m_state->reportValidationError(m_failure);
        else {
            native = wpe_webgpu_render_recorder_finish_bundle(recorder.get(), m_state->native());
            if (!native)
                m_state->reportNativeFailure("Render bundle creation"_s);
        }
        auto bundle = m_state->adoptRenderBundle(native);
        bundle->setLabel(String { descriptor.label });
        return bundle;
    }

    String m_failure;
};

} // anonymous namespace

Ref<RenderBundle> WPEPrototypeDeviceState::adoptRenderBundle(wpe_webgpu_render_bundle* native)
{
    auto bundle = adoptRef(*new WPEWebGPURenderBundle(native));
    if (native)
        m_bundles.add(bundle.get());
    return bundle;
}

wpe_webgpu_render_bundle* WPEPrototypeDeviceState::nativeBundle(const RenderBundle& bundle) const
{
    if (!native() || !m_bundles.contains(bundle))
        return nullptr;
    return static_cast<const WPEWebGPURenderBundle&>(bundle).native();
}

Ref<RenderBundleEncoder> createWPEWebGPURenderBundleEncoder(WPEPrototypeDeviceState& state, const RenderBundleEncoderDescriptor& descriptor)
{
    auto colorFormats = descriptor.colorFormats.map([](auto& format) { return wpeNative(format); });
    wpe_webgpu_render_bundle_descriptor resolved {
        .color_formats = colorFormats.span().data(),
        .color_format_count = colorFormats.size(),
        .depth_stencil_format = wpeNative(descriptor.depthStencilFormat),
        .depth_read_only = descriptor.depthReadOnly,
        .stencil_read_only = descriptor.stencilReadOnly,
        .sample_count = descriptor.sampleCount,
    };
    NativeRenderRecorder recorder(wpe_webgpu_render_bundle_recorder_create(state.native(), &resolved), wpe_webgpu_render_recorder_release);
    if (!recorder)
        state.reportNativeFailure("Render bundle encoder creation"_s);
    auto encoder = adoptRef(*new WPEWebGPURenderBundleEncoder(state, WTF::move(recorder)));
    encoder->setLabel(String { descriptor.label });
    return encoder;
}

} // namespace WebCore::WebGPU
