#include "config.h"
#include "WPEWebGPUShaderModule.h"

#include "WPEWebGPUDevice.h"

#include <WebCore/WebGPUCompilationInfo.h>
#include <WebCore/WebGPUShaderModuleDescriptor.h>
#include <memory>
#include <wpe_webgpu_shader.h>
#include <wtf/Assertions.h>

namespace WebCore::WebGPU {

namespace {

using NativeShaderModule = std::unique_ptr<wpe_webgpu_shader_module, decltype(&wpe_webgpu_shader_module_release)>;

CompilationMessageType messageType(uint32_t kind)
{
    switch (kind) {
    case WPE_WEBGPU_SHADER_MESSAGE_ERROR:
        return CompilationMessageType::Error;
    case WPE_WEBGPU_SHADER_MESSAGE_WARNING:
        return CompilationMessageType::Warning;
    case WPE_WEBGPU_SHADER_MESSAGE_INFO:
        return CompilationMessageType::Info;
    }
    RELEASE_ASSERT_NOT_REACHED();
}

class WPEWebGPUShaderModule final : public ShaderModule {
public:
    explicit WPEWebGPUShaderModule(NativeShaderModule&& backing)
        : m_backing(WTF::move(backing))
    {
    }

    wpe_webgpu_shader_module* native() const { return m_backing.get(); }

private:
    void compilationInfo(CompletionHandler<void(Ref<CompilationInfo>&&)>&& callback) final
    {
        Vector<Ref<CompilationMessage>> messages;
        auto count = wpe_webgpu_shader_module_message_count(m_backing.get());
        for (size_t index = 0; index < count; ++index) {
            wpe_webgpu_shader_message message;
            RELEASE_ASSERT(wpe_webgpu_shader_module_message(m_backing.get(), index, &message));
            auto text = String::fromUTF8(unsafeMakeSpan(message.text, message.text_length));
            messages.append(CompilationMessage::create(WTF::move(text), messageType(message.kind), message.line_number, message.line_position, message.offset, message.length));
        }
        callback(CompilationInfo::create(WTF::move(messages)));
    }

    void setLabelInternal(const String&) final { } // WebCore retains the label.

    NativeShaderModule m_backing;
};

} // anonymous namespace

wpe_webgpu_shader_module* WPEPrototypeDeviceState::nativeShader(const ShaderModule& module) const
{
    if (!native() || !m_shaders.contains(module))
        return nullptr;
    return static_cast<const WPEWebGPUShaderModule&>(module).native();
}

RefPtr<ShaderModule> createWPEPrototypeShaderModule(wpe_webgpu_device* device, const ShaderModuleDescriptor& descriptor)
{
    if (!device || !descriptor.hints.isEmpty())
        return nullptr;
    auto code = descriptor.code.tryGetUTF8();
    if (!code)
        return nullptr;
    auto bytes = byteCast<uint8_t>(code->span());
    NativeShaderModule backing(wpe_webgpu_shader_module_create(device, bytes.data(), bytes.size()), wpe_webgpu_shader_module_release);
    if (!backing)
        return nullptr;
    auto shader = adoptRef(*new WPEWebGPUShaderModule(WTF::move(backing)));
    shader->setLabel(String { descriptor.label });
    return shader;
}

} // namespace WebCore::WebGPU
