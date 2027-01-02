#include "config.h"

#include "WPEWebGPUDevice.h"
#include <WebCore/WebGPUQuerySetDescriptor.h>

namespace WebCore::WebGPU {

namespace {

class WPEWebGPUQuerySet final : public QuerySet {
public:
    explicit WPEWebGPUQuerySet(wpe_webgpu_query_set* backing)
        : m_backing(backing, wpe_webgpu_query_set_release)
    {
    }

    wpe_webgpu_query_set* native() const { return m_backing.get(); }

private:
    void destroy() final { wpe_webgpu_query_set_destroy(m_backing.get()); }
    void setLabelInternal(const String&) final { } // WebCore retains the label.

    const std::unique_ptr<wpe_webgpu_query_set, decltype(&wpe_webgpu_query_set_release)> m_backing;
};

} // anonymous namespace

Ref<QuerySet> WPEPrototypeDeviceState::createQuerySet(const QuerySetDescriptor& descriptor)
{
    wpe_webgpu_query_set* backing = nullptr;
    if (descriptor.type != QueryType::Occlusion)
        reportValidationError("Query set creation failed: timestamp queries are not supported"_s);
    else {
        backing = wpe_webgpu_occlusion_query_set_create(native(), descriptor.count);
        if (!backing)
            reportNativeFailure("Query set creation"_s);
    }
    auto querySet = adoptRef(*new WPEWebGPUQuerySet(backing));
    querySet->setLabel(String { descriptor.label });
    if (backing)
        m_querySets.add(querySet.get());
    return querySet;
}

wpe_webgpu_query_set* WPEPrototypeDeviceState::nativeQuerySet(const QuerySet& querySet) const
{
    if (!native() || !m_querySets.contains(querySet))
        return nullptr;
    return static_cast<const WPEWebGPUQuerySet&>(querySet).native();
}

} // namespace WebCore::WebGPU
