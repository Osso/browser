#pragma once

#include <WebCore/WebGPUAddressMode.h>
#include <WebCore/WebGPUBlendFactor.h>
#include <WebCore/WebGPUBlendOperation.h>
#include <WebCore/WebGPUBufferBindingType.h>
#include <WebCore/WebGPUColorWrite.h>
#include <WebCore/WebGPUCompareFunction.h>
#include <WebCore/WebGPUCullMode.h>
#include <WebCore/WebGPUFilterMode.h>
#include <WebCore/WebGPUFrontFace.h>
#include <WebCore/WebGPUIndexFormat.h>
#include <WebCore/WebGPULoadOp.h>
#include <WebCore/WebGPUPrimitiveTopology.h>
#include <WebCore/WebGPUSamplerBindingType.h>
#include <WebCore/WebGPUShaderStage.h>
#include <WebCore/WebGPUStencilOperation.h>
#include <WebCore/WebGPUStorageTextureAccess.h>
#include <WebCore/WebGPUStoreOp.h>
#include <WebCore/WebGPUTextureAspect.h>
#include <WebCore/WebGPUTextureDimension.h>
#include <WebCore/WebGPUTextureFormat.h>
#include <WebCore/WebGPUTextureSampleType.h>
#include <WebCore/WebGPUTextureUsage.h>
#include <WebCore/WebGPUTextureViewDimension.h>
#include <WebCore/WebGPUVertexFormat.h>
#include <WebCore/WebGPUVertexStepMode.h>
#include <optional>
#include <type_traits>
#include <wpe_webgpu_texture.h>
#include <wtf/text/WTFString.h>

namespace WebCore::WebGPU {

// The native ABI carries WebCore enumerators by value, and the tables in
// native/src/enums.rs decode them. An absent optional is WPE_WEBGPU_ABSENT.
template<typename Enum> requires std::is_enum_v<Enum>
constexpr uint32_t wpeNative(Enum value)
{
    return static_cast<uint32_t>(value);
}

template<typename Value>
constexpr uint32_t wpeNative(const std::optional<Value>& value)
{
    return value ? static_cast<uint32_t>(*value) : WPE_WEBGPU_ABSENT;
}

// Anchors for the order of the enumerators in the decode tables.
static_assert(wpeNative(AddressMode::MirrorRepeat) == 2);
static_assert(wpeNative(BlendFactor::OneMinusConstant) == 12);
static_assert(wpeNative(BlendOperation::Max) == 4);
static_assert(wpeNative(BufferBindingType::ReadOnlyStorage) == 2);
static_assert(wpeNative(CompareFunction::Always) == 7);
static_assert(wpeNative(CullMode::Back) == 2);
static_assert(wpeNative(FilterMode::Linear) == 1 && wpeNative(MipmapFilterMode::Linear) == 1);
static_assert(wpeNative(FrontFace::CW) == 1);
static_assert(wpeNative(IndexFormat::Uint32) == 1);
static_assert(wpeNative(LoadOp::Clear) == 1 && wpeNative(StoreOp::Discard) == 1);
static_assert(wpeNative(PrimitiveTopology::TriangleStrip) == 4);
static_assert(wpeNative(SamplerBindingType::Comparison) == 2);
static_assert(wpeNative(StencilOperation::DecrementWrap) == 7);
static_assert(wpeNative(StorageTextureAccess::ReadWrite) == 2);
static_assert(wpeNative(TextureAspect::StencilOnly) == 1 && wpeNative(TextureAspect::DepthOnly) == 2);
static_assert(wpeNative(TextureDimension::_3d) == 2);
static_assert(wpeNative(TextureSampleType::Uint) == 4);
static_assert(wpeNative(TextureViewDimension::CubeArray) == 4 && wpeNative(TextureViewDimension::_3d) == 5);
static_assert(wpeNative(VertexFormat::Unorm8x4Bgra) == 40);
static_assert(wpeNative(VertexStepMode::Instance) == 1);
static_assert(wpeNative(TextureFormat::Rgba8unorm) == 21 && wpeNative(TextureFormat::Bgra8unormSRGB) == 27);
static_assert(wpeNative(TextureFormat::Rgba16float) == 39 && wpeNative(TextureFormat::Depth24plus) == 45);
static_assert(wpeNative(TextureUsage::RenderAttachment) == WPE_WEBGPU_TEXTURE_RENDER_ATTACHMENT);
static_assert(wpeNative(ShaderStage::Compute) == 4);

struct WPENativeFailure {
    enum class Kind : uint8_t { Validation, OutOfMemory, Internal };

    Kind kind { Kind::Validation };
    String message;
};

// The reason of the last rejected native call on this thread. Call it before
// any other native call.
WPENativeFailure takeWPENativeFailure(ASCIILiteral operation);

} // namespace WebCore::WebGPU
