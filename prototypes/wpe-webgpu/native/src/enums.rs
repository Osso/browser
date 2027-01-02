//! WebCore::WebGPU enum values, as ordinals in WebCore's declaration order.
//! `WPEWebGPUNative.h` asserts that order at compile time.

use crate::guard::reject;

/// The value of an absent optional enum or count.
pub(crate) const ABSENT: u32 = u32::MAX;

pub(crate) fn decode<T: Copy>(table: &[T], ordinal: u32) -> Option<T> {
    match table.get(ordinal as usize) {
        Some(value) => Some(*value),
        None => reject(format!(
            "Unsupported {} value {ordinal}.",
            std::any::type_name::<T>()
        )),
    }
}

pub(crate) fn decode_optional<T: Copy>(table: &[T], ordinal: u32) -> Option<Option<T>> {
    if ordinal == ABSENT {
        return Some(None);
    }
    decode(table, ordinal).map(Some)
}

pub(crate) fn optional_count(value: u32) -> Option<u32> {
    (value != ABSENT).then_some(value)
}

pub(crate) const VERTEX_FORMATS: &[wgpu::VertexFormat] = &[
    wgpu::VertexFormat::Uint8,
    wgpu::VertexFormat::Uint8x2,
    wgpu::VertexFormat::Uint8x4,
    wgpu::VertexFormat::Sint8,
    wgpu::VertexFormat::Sint8x2,
    wgpu::VertexFormat::Sint8x4,
    wgpu::VertexFormat::Unorm8,
    wgpu::VertexFormat::Unorm8x2,
    wgpu::VertexFormat::Unorm8x4,
    wgpu::VertexFormat::Snorm8,
    wgpu::VertexFormat::Snorm8x2,
    wgpu::VertexFormat::Snorm8x4,
    wgpu::VertexFormat::Uint16,
    wgpu::VertexFormat::Uint16x2,
    wgpu::VertexFormat::Uint16x4,
    wgpu::VertexFormat::Sint16,
    wgpu::VertexFormat::Sint16x2,
    wgpu::VertexFormat::Sint16x4,
    wgpu::VertexFormat::Unorm16,
    wgpu::VertexFormat::Unorm16x2,
    wgpu::VertexFormat::Unorm16x4,
    wgpu::VertexFormat::Snorm16,
    wgpu::VertexFormat::Snorm16x2,
    wgpu::VertexFormat::Snorm16x4,
    wgpu::VertexFormat::Float16,
    wgpu::VertexFormat::Float16x2,
    wgpu::VertexFormat::Float16x4,
    wgpu::VertexFormat::Float32,
    wgpu::VertexFormat::Float32x2,
    wgpu::VertexFormat::Float32x3,
    wgpu::VertexFormat::Float32x4,
    wgpu::VertexFormat::Uint32,
    wgpu::VertexFormat::Uint32x2,
    wgpu::VertexFormat::Uint32x3,
    wgpu::VertexFormat::Uint32x4,
    wgpu::VertexFormat::Sint32,
    wgpu::VertexFormat::Sint32x2,
    wgpu::VertexFormat::Sint32x3,
    wgpu::VertexFormat::Sint32x4,
    wgpu::VertexFormat::Unorm10_10_10_2,
    wgpu::VertexFormat::Unorm8x4Bgra,
];

pub(crate) const COMPARE_FUNCTIONS: &[wgpu::CompareFunction] = &[
    wgpu::CompareFunction::Never,
    wgpu::CompareFunction::Less,
    wgpu::CompareFunction::Equal,
    wgpu::CompareFunction::LessEqual,
    wgpu::CompareFunction::Greater,
    wgpu::CompareFunction::NotEqual,
    wgpu::CompareFunction::GreaterEqual,
    wgpu::CompareFunction::Always,
];

pub(crate) const BLEND_FACTORS: &[wgpu::BlendFactor] = &[
    wgpu::BlendFactor::Zero,
    wgpu::BlendFactor::One,
    wgpu::BlendFactor::Src,
    wgpu::BlendFactor::OneMinusSrc,
    wgpu::BlendFactor::SrcAlpha,
    wgpu::BlendFactor::OneMinusSrcAlpha,
    wgpu::BlendFactor::Dst,
    wgpu::BlendFactor::OneMinusDst,
    wgpu::BlendFactor::DstAlpha,
    wgpu::BlendFactor::OneMinusDstAlpha,
    wgpu::BlendFactor::SrcAlphaSaturated,
    wgpu::BlendFactor::Constant,
    wgpu::BlendFactor::OneMinusConstant,
];

pub(crate) const BLEND_OPERATIONS: &[wgpu::BlendOperation] = &[
    wgpu::BlendOperation::Add,
    wgpu::BlendOperation::Subtract,
    wgpu::BlendOperation::ReverseSubtract,
    wgpu::BlendOperation::Min,
    wgpu::BlendOperation::Max,
];

pub(crate) const STENCIL_OPERATIONS: &[wgpu::StencilOperation] = &[
    wgpu::StencilOperation::Keep,
    wgpu::StencilOperation::Zero,
    wgpu::StencilOperation::Replace,
    wgpu::StencilOperation::Invert,
    wgpu::StencilOperation::IncrementClamp,
    wgpu::StencilOperation::DecrementClamp,
    wgpu::StencilOperation::IncrementWrap,
    wgpu::StencilOperation::DecrementWrap,
];

pub(crate) const TOPOLOGIES: &[wgpu::PrimitiveTopology] = &[
    wgpu::PrimitiveTopology::PointList,
    wgpu::PrimitiveTopology::LineList,
    wgpu::PrimitiveTopology::LineStrip,
    wgpu::PrimitiveTopology::TriangleList,
    wgpu::PrimitiveTopology::TriangleStrip,
];

pub(crate) const INDEX_FORMATS: &[wgpu::IndexFormat] =
    &[wgpu::IndexFormat::Uint16, wgpu::IndexFormat::Uint32];

pub(crate) const FRONT_FACES: &[wgpu::FrontFace] = &[wgpu::FrontFace::Ccw, wgpu::FrontFace::Cw];

pub(crate) const CULL_MODES: &[Option<wgpu::Face>] =
    &[None, Some(wgpu::Face::Front), Some(wgpu::Face::Back)];

pub(crate) const STEP_MODES: &[wgpu::VertexStepMode] =
    &[wgpu::VertexStepMode::Vertex, wgpu::VertexStepMode::Instance];

pub(crate) const TEXTURE_DIMENSIONS: &[wgpu::TextureDimension] = &[
    wgpu::TextureDimension::D1,
    wgpu::TextureDimension::D2,
    wgpu::TextureDimension::D3,
];

pub(crate) const VIEW_DIMENSIONS: &[wgpu::TextureViewDimension] = &[
    wgpu::TextureViewDimension::D1,
    wgpu::TextureViewDimension::D2,
    wgpu::TextureViewDimension::D2Array,
    wgpu::TextureViewDimension::Cube,
    wgpu::TextureViewDimension::CubeArray,
    wgpu::TextureViewDimension::D3,
];

pub(crate) const TEXTURE_ASPECTS: &[wgpu::TextureAspect] = &[
    wgpu::TextureAspect::All,
    wgpu::TextureAspect::StencilOnly,
    wgpu::TextureAspect::DepthOnly,
];

pub(crate) const ADDRESS_MODES: &[wgpu::AddressMode] = &[
    wgpu::AddressMode::ClampToEdge,
    wgpu::AddressMode::Repeat,
    wgpu::AddressMode::MirrorRepeat,
];

pub(crate) const FILTER_MODES: &[wgpu::FilterMode] =
    &[wgpu::FilterMode::Nearest, wgpu::FilterMode::Linear];

pub(crate) const MIPMAP_FILTER_MODES: &[wgpu::MipmapFilterMode] = &[
    wgpu::MipmapFilterMode::Nearest,
    wgpu::MipmapFilterMode::Linear,
];

pub(crate) const SAMPLER_TYPES: &[wgpu::SamplerBindingType] = &[
    wgpu::SamplerBindingType::Filtering,
    wgpu::SamplerBindingType::NonFiltering,
    wgpu::SamplerBindingType::Comparison,
];

pub(crate) const STORAGE_ACCESSES: &[wgpu::StorageTextureAccess] = &[
    wgpu::StorageTextureAccess::WriteOnly,
    wgpu::StorageTextureAccess::ReadOnly,
    wgpu::StorageTextureAccess::ReadWrite,
];

pub(crate) const STORE_OPS: &[wgpu::StoreOp] = &[wgpu::StoreOp::Store, wgpu::StoreOp::Discard];

pub(crate) const BUFFER_TYPES: &[wgpu::BufferBindingType] = &[
    wgpu::BufferBindingType::Uniform,
    wgpu::BufferBindingType::Storage { read_only: false },
    wgpu::BufferBindingType::Storage { read_only: true },
];

pub(crate) const SAMPLE_TYPES: &[wgpu::TextureSampleType] = &[
    wgpu::TextureSampleType::Float { filterable: true },
    wgpu::TextureSampleType::Float { filterable: false },
    wgpu::TextureSampleType::Depth,
    wgpu::TextureSampleType::Sint,
    wgpu::TextureSampleType::Uint,
];

// The ASTC formats follow in WebCore. No device here has that feature.
pub(crate) const TEXTURE_FORMATS: &[wgpu::TextureFormat] = &[
    wgpu::TextureFormat::R8Unorm,
    wgpu::TextureFormat::R8Snorm,
    wgpu::TextureFormat::R8Uint,
    wgpu::TextureFormat::R8Sint,
    wgpu::TextureFormat::R16Unorm,
    wgpu::TextureFormat::R16Snorm,
    wgpu::TextureFormat::R16Uint,
    wgpu::TextureFormat::R16Sint,
    wgpu::TextureFormat::R16Float,
    wgpu::TextureFormat::Rg8Unorm,
    wgpu::TextureFormat::Rg8Snorm,
    wgpu::TextureFormat::Rg8Uint,
    wgpu::TextureFormat::Rg8Sint,
    wgpu::TextureFormat::R32Uint,
    wgpu::TextureFormat::R32Sint,
    wgpu::TextureFormat::R32Float,
    wgpu::TextureFormat::Rg16Unorm,
    wgpu::TextureFormat::Rg16Snorm,
    wgpu::TextureFormat::Rg16Uint,
    wgpu::TextureFormat::Rg16Sint,
    wgpu::TextureFormat::Rg16Float,
    wgpu::TextureFormat::Rgba8Unorm,
    wgpu::TextureFormat::Rgba8UnormSrgb,
    wgpu::TextureFormat::Rgba8Snorm,
    wgpu::TextureFormat::Rgba8Uint,
    wgpu::TextureFormat::Rgba8Sint,
    wgpu::TextureFormat::Bgra8Unorm,
    wgpu::TextureFormat::Bgra8UnormSrgb,
    wgpu::TextureFormat::Rgb9e5Ufloat,
    wgpu::TextureFormat::Rgb10a2Uint,
    wgpu::TextureFormat::Rgb10a2Unorm,
    wgpu::TextureFormat::Rg11b10Ufloat,
    wgpu::TextureFormat::Rg32Uint,
    wgpu::TextureFormat::Rg32Sint,
    wgpu::TextureFormat::Rg32Float,
    wgpu::TextureFormat::Rgba16Unorm,
    wgpu::TextureFormat::Rgba16Snorm,
    wgpu::TextureFormat::Rgba16Uint,
    wgpu::TextureFormat::Rgba16Sint,
    wgpu::TextureFormat::Rgba16Float,
    wgpu::TextureFormat::Rgba32Uint,
    wgpu::TextureFormat::Rgba32Sint,
    wgpu::TextureFormat::Rgba32Float,
    wgpu::TextureFormat::Stencil8,
    wgpu::TextureFormat::Depth16Unorm,
    wgpu::TextureFormat::Depth24Plus,
    wgpu::TextureFormat::Depth24PlusStencil8,
    wgpu::TextureFormat::Depth32Float,
    wgpu::TextureFormat::Depth32FloatStencil8,
    wgpu::TextureFormat::Bc1RgbaUnorm,
    wgpu::TextureFormat::Bc1RgbaUnormSrgb,
    wgpu::TextureFormat::Bc2RgbaUnorm,
    wgpu::TextureFormat::Bc2RgbaUnormSrgb,
    wgpu::TextureFormat::Bc3RgbaUnorm,
    wgpu::TextureFormat::Bc3RgbaUnormSrgb,
    wgpu::TextureFormat::Bc4RUnorm,
    wgpu::TextureFormat::Bc4RSnorm,
    wgpu::TextureFormat::Bc5RgUnorm,
    wgpu::TextureFormat::Bc5RgSnorm,
    wgpu::TextureFormat::Bc6hRgbUfloat,
    wgpu::TextureFormat::Bc6hRgbFloat,
    wgpu::TextureFormat::Bc7RgbaUnorm,
    wgpu::TextureFormat::Bc7RgbaUnormSrgb,
    wgpu::TextureFormat::Etc2Rgb8Unorm,
    wgpu::TextureFormat::Etc2Rgb8UnormSrgb,
    wgpu::TextureFormat::Etc2Rgb8A1Unorm,
    wgpu::TextureFormat::Etc2Rgb8A1UnormSrgb,
    wgpu::TextureFormat::Etc2Rgba8Unorm,
    wgpu::TextureFormat::Etc2Rgba8UnormSrgb,
    wgpu::TextureFormat::EacR11Unorm,
    wgpu::TextureFormat::EacR11Snorm,
    wgpu::TextureFormat::EacRg11Unorm,
    wgpu::TextureFormat::EacRg11Snorm,
];
