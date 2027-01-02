use crate::enums::{
    BUFFER_TYPES, SAMPLE_TYPES, SAMPLER_TYPES, STORAGE_ACCESSES, TEXTURE_FORMATS, VIEW_DIMENSIONS,
    decode,
};
use crate::guard::reject;

pub(crate) const BUFFER: u32 = 0;
pub(crate) const SAMPLER: u32 = 1;
pub(crate) const TEXTURE: u32 = 2;
pub(crate) const STORAGE_TEXTURE: u32 = 3;

/// Matches wpe_webgpu_bind_group_layout_entry. `kind` selects the enum of
/// `kind_type` and the fields that apply.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct BindGroupLayoutEntry {
    pub binding: u32,
    pub visibility: u32,
    pub kind: u32,
    pub kind_type: u32,
    pub format: u32,
    pub view_dimension: u32,
    pub multisampled: bool,
    pub has_dynamic_offset: bool,
    pub min_binding_size: u64,
}

impl BindGroupLayoutEntry {
    fn binding_type(&self) -> Option<wgpu::BindingType> {
        match self.kind {
            BUFFER => Some(wgpu::BindingType::Buffer {
                ty: decode(BUFFER_TYPES, self.kind_type)?,
                has_dynamic_offset: self.has_dynamic_offset,
                min_binding_size: wgpu::BufferSize::new(self.min_binding_size),
            }),
            SAMPLER => decode(SAMPLER_TYPES, self.kind_type).map(wgpu::BindingType::Sampler),
            TEXTURE => Some(wgpu::BindingType::Texture {
                sample_type: decode(SAMPLE_TYPES, self.kind_type)?,
                view_dimension: decode(VIEW_DIMENSIONS, self.view_dimension)?,
                multisampled: self.multisampled,
            }),
            STORAGE_TEXTURE => Some(wgpu::BindingType::StorageTexture {
                access: decode(STORAGE_ACCESSES, self.kind_type)?,
                format: decode(TEXTURE_FORMATS, self.format)?,
                view_dimension: decode(VIEW_DIMENSIONS, self.view_dimension)?,
            }),
            _ => reject("The binding kind is not supported."),
        }
    }

    pub(super) fn resolve(&self) -> Option<wgpu::BindGroupLayoutEntry> {
        let stages = wgpu::ShaderStages::VERTEX_FRAGMENT | wgpu::ShaderStages::COMPUTE;
        let visibility = wgpu::ShaderStages::from_bits(self.visibility)
            .filter(|visibility| stages.contains(*visibility));
        let Some(visibility) = visibility else {
            return reject("The shader stage visibility is invalid.");
        };
        Some(wgpu::BindGroupLayoutEntry {
            binding: self.binding,
            visibility,
            ty: self.binding_type()?,
            count: None,
        })
    }
}
