#pragma once

#include <WebCore/WebGPUCompositorIntegration.h>
#include <WebCore/WebGPUPresentationContext.h>

namespace WebCore::WebGPU {

Ref<CompositorIntegration> createWPECompositorIntegration();
// The GPU backing must verify that the compositor belongs to it before calling this.
RefPtr<PresentationContext> createWPEPresentationContext(CompositorIntegration&);

} // namespace WebCore::WebGPU
