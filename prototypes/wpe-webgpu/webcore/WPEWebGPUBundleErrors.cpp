#include "config.h"
#include "WPEWebGPUBundleErrors.h"

#include "WPEWebGPUDevice.h"
#include <WebCore/WebGPURenderBundle.h>

namespace WebCore::WebGPU {

namespace {

class WPEPrototypeInvalidRenderBundle final : public RenderBundle {
private:
    void setLabelInternal(const String&) final { }
};

class WPEPrototypeInvalidRenderBundleEncoder final : public RenderBundleEncoder {
public:
    explicit WPEPrototypeInvalidRenderBundleEncoder(WPEPrototypeDeviceState& state)
        : m_state(state)
    {
    }

private:
    void rejectOperation()
    {
        Ref state = m_state;
        state->reportValidationError("WPE WebGPU render bundle encoder is invalid"_s);
    }

    void setPipeline(const RenderPipeline&) final { rejectOperation(); }
    void setIndexBuffer(const Buffer&, IndexFormat, Size64, std::optional<Size64>) final { rejectOperation(); }
    void setVertexBuffer(Index32, const Buffer*, Size64, std::optional<Size64>) final { rejectOperation(); }
    void draw(Size32, Size32, Size32, Size32) final { rejectOperation(); }
    void drawIndexed(Size32, Size32, Size32, SignedOffset32, Size32) final { rejectOperation(); }
    void drawIndirect(const Buffer&, Size64) final { rejectOperation(); }
    void drawIndexedIndirect(const Buffer&, Size64) final { rejectOperation(); }
    void setBindGroup(Index32, const BindGroup*, std::optional<Vector<BufferDynamicOffset>>&&) final { rejectOperation(); }
    void setBindGroup(Index32, const BindGroup*, std::span<const uint32_t>, Size64, Size32) final { rejectOperation(); }
    void pushDebugGroup(String&&) final { rejectOperation(); }
    void popDebugGroup() final { rejectOperation(); }
    void insertDebugMarker(String&&) final { rejectOperation(); }

    RefPtr<RenderBundle> finish(const RenderBundleDescriptor& descriptor) final
    {
        auto bundle = adoptRef(*new WPEPrototypeInvalidRenderBundle);
        bundle->setLabel(String { descriptor.label });
        rejectOperation();
        return bundle;
    }

    void setLabelInternal(const String&) final { }

    const Ref<WPEPrototypeDeviceState> m_state;
};

class WPEPrototypeInvalidQuerySet final : public QuerySet {
private:
    void destroy() final { }
    void setLabelInternal(const String&) final { }
};

} // anonymous namespace

Ref<RenderBundleEncoder> createWPEInvalidRenderBundleEncoder(WPEPrototypeDeviceState& state)
{
    return adoptRef(*new WPEPrototypeInvalidRenderBundleEncoder(state));
}

Ref<QuerySet> createWPEInvalidQuerySet()
{
    return adoptRef(*new WPEPrototypeInvalidQuerySet);
}

} // namespace WebCore::WebGPU
