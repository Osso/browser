#pragma once

#include <WebCore/WebGPUBindGroup.h>
#include <memory>
#include <wpe_webgpu_bind_group.h>

namespace WebCore::WebGPU {

class WPEPrototypeDeviceState;

class WPEWebGPUBindGroup final : public BindGroup {
private:
    friend class WPEPrototypeDeviceState;

    using NativeBindGroup = std::unique_ptr<wpe_webgpu_bind_group, decltype(&wpe_webgpu_bind_group_release)>;
    explicit WPEWebGPUBindGroup(NativeBindGroup&&);
    wpe_webgpu_bind_group* native() const { return m_backing.get(); }

    bool updateExternalTextures(ExternalTexture&) final { return false; }
    void setLabelInternal(const String&) final { } // WebCore retains the label.

    NativeBindGroup m_backing;
};

} // namespace WebCore::WebGPU
