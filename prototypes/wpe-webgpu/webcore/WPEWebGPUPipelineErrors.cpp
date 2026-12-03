#include "config.h"
#include "WPEWebGPUPipelineErrors.h"

#include "WPEWebGPUDevice.h"
#include <WebCore/WebGPUCompilationInfo.h>

namespace WebCore::WebGPU {

namespace {

template<typename Resource>
class InvalidResource final : public Resource {
private:
    void setLabelInternal(const String&) final { } // WebCore retains the label.
};

class InvalidBindGroup final : public BindGroup {
private:
    bool updateExternalTextures(ExternalTexture&) final { return false; }
    void setLabelInternal(const String&) final { }
};

class InvalidShaderModule final : public ShaderModule {
public:
    explicit InvalidShaderModule(const String& reason)
        : m_reason(reason.isEmpty() ? "WPE WebGPU shader module creation failed"_s : reason)
    {
    }

private:
    void compilationInfo(CompletionHandler<void(Ref<CompilationInfo>&&)>&& callback) final
    {
        Vector<Ref<CompilationMessage>> messages;
        messages.append(CompilationMessage::create(m_reason, CompilationMessageType::Error, 0, 0, 0, 0));
        callback(CompilationInfo::create(WTF::move(messages)));
    }

    void setLabelInternal(const String&) final { }

    const String m_reason;
};

template<typename Pipeline>
class InvalidPipeline final : public Pipeline {
public:
    explicit InvalidPipeline(WPEPrototypeDeviceState& state)
        : m_state(state)
    {
    }

private:
    Ref<BindGroupLayout> getBindGroupLayout(uint32_t) final
    {
        Ref state = m_state;
        state->reportValidationError("Cannot get a bind group layout from an invalid WPE WebGPU pipeline"_s);
        return createWPEInvalidBindGroupLayout();
    }

    void setLabelInternal(const String&) final { }

    const Ref<WPEPrototypeDeviceState> m_state;
};

} // anonymous namespace

Ref<Sampler> createWPEInvalidSampler()
{
    return adoptRef(*new InvalidResource<Sampler>);
}

Ref<BindGroupLayout> createWPEInvalidBindGroupLayout()
{
    return adoptRef(*new InvalidResource<BindGroupLayout>);
}

Ref<PipelineLayout> createWPEInvalidPipelineLayout()
{
    return adoptRef(*new InvalidResource<PipelineLayout>);
}

Ref<BindGroup> createWPEInvalidBindGroup()
{
    return adoptRef(*new InvalidBindGroup);
}

Ref<ShaderModule> createWPEInvalidShaderModule(const String& reason)
{
    return adoptRef(*new InvalidShaderModule(reason));
}

Ref<RenderPipeline> createWPEInvalidRenderPipeline(WPEPrototypeDeviceState& state)
{
    return adoptRef(*new InvalidPipeline<RenderPipeline>(state));
}

Ref<ComputePipeline> createWPEInvalidComputePipeline(WPEPrototypeDeviceState& state)
{
    return adoptRef(*new InvalidPipeline<ComputePipeline>(state));
}

} // namespace WebCore::WebGPU
