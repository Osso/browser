#pragma once

#include <optional>
#include <wpe_webgpu_pipeline.h>
#include <wtf/Vector.h>

namespace WebCore::WebGPU {

struct BindGroupLayoutDescriptor;

// A disengaged optional means the descriptor is invalid or unsupported by the
// prototype. An engaged empty vector describes a real empty layout.
std::optional<Vector<wpe_webgpu_bind_group_layout_entry>> convertWPEPrototypeBindGroupLayoutEntries(const BindGroupLayoutDescriptor&);

} // namespace WebCore::WebGPU
