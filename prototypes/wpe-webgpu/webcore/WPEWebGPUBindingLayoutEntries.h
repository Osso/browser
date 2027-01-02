#pragma once

#include <optional>
#include <wpe_webgpu_pipeline.h>
#include <wtf/Vector.h>

namespace WebCore::WebGPU {

struct BindGroupLayoutDescriptor;

// Disengaged when an entry has no binding type, more than one, or an external texture.
std::optional<Vector<wpe_webgpu_bind_group_layout_entry>> convertWPEPrototypeBindGroupLayoutEntries(const BindGroupLayoutDescriptor&);

} // namespace WebCore::WebGPU
