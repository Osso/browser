// Called by the standalone device smoke test; requires a real hardware device.
#include "config.h"
#include "WPEWebGPUShaderModule.h"

#include <WebCore/WebGPUCompilationInfo.h>
#include <WebCore/WebGPUShaderModuleDescriptor.h>
#include <wtf/Assertions.h>

using namespace WebCore::WebGPU;

namespace {

class TestPipelineLayout final : public PipelineLayout {
private:
    void setLabelInternal(const String&) final { }
};

} // anonymous namespace

void testWPEPrototypeShaderModule(wpe_webgpu_device* device)
{
    ShaderModuleDescriptor descriptor;
    descriptor.label = "Compute shader"_s;
    descriptor.code = "@compute @workgroup_size(1) fn main() {}"_s;
    RELEASE_ASSERT(!createWPEPrototypeShaderModule(nullptr, descriptor));

    auto shader = createWPEPrototypeShaderModule(device, descriptor);
    RELEASE_ASSERT(shader && shader->label() == descriptor.label);
    shader->setLabel("Renamed shader"_s);
    RELEASE_ASSERT(shader->label() == "Renamed shader"_s);

    bool called = false;
    shader->compilationInfo([&](Ref<CompilationInfo>&& info) {
        RELEASE_ASSERT(!called);
        called = true;
        RELEASE_ASSERT(info->messages().isEmpty());
    });
    RELEASE_ASSERT(called);
    shader = nullptr;

    auto layout = adoptRef(*new TestPipelineLayout);
    descriptor.hints.append({ "main"_s, { WeakRef<PipelineLayout> { layout.get() } } });
    RELEASE_ASSERT(!createWPEPrototypeShaderModule(device, descriptor));
    descriptor.hints.clear();

    descriptor.code = "@compute @workgroup_size(1) fn main( {"_s;
    RELEASE_ASSERT(!createWPEPrototypeShaderModule(device, descriptor));
    descriptor.code = "@compute @workgroup_size(1) fn main() { let n: u32 = true; }"_s;
    RELEASE_ASSERT(!createWPEPrototypeShaderModule(device, descriptor));
    constexpr char sourceWithNull[] = "@compute @workgroup_size(1) fn main() {}\0invalid";
    descriptor.code = String::fromUTF8(std::span { sourceWithNull }.first(sizeof(sourceWithNull) - 1));
    RELEASE_ASSERT(!createWPEPrototypeShaderModule(device, descriptor));
    descriptor.code = String::fromUTF8("// \xc3\xa9\n@compute @workgroup_size(1) fn main() {}");
    RELEASE_ASSERT(createWPEPrototypeShaderModule(device, descriptor));
}
