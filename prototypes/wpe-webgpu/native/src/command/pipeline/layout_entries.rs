use super::{NativeBindGroupLayout, NativeDevice, poll_live_device};
use std::mem::size_of;

pub const UNIFORM_BUFFER: u32 = 1;
pub const READ_ONLY_STORAGE_BUFFER: u32 = 2;
pub const FILTERING_SAMPLER: u32 = 3;
pub const FLOAT_TEXTURE_2D: u32 = 4;
pub const UNFILTERABLE_FLOAT_TEXTURE_2D: u32 = 5;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct BindGroupLayoutEntry {
    pub binding: u32,
    pub visibility: u32,
    pub kind: u32,
    pub has_dynamic_offset: u32,
    pub min_binding_size: u64,
}

impl BindGroupLayoutEntry {
    fn buffer(&self, ty: wgpu::BufferBindingType) -> Option<wgpu::BindingType> {
        if self.has_dynamic_offset > 1 {
            return None;
        }
        Some(wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: self.has_dynamic_offset != 0,
            min_binding_size: wgpu::BufferSize::new(self.min_binding_size),
        })
    }

    fn texture(filterable: bool) -> wgpu::BindingType {
        wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        }
    }

    fn binding_type(&self) -> Option<wgpu::BindingType> {
        match self.kind {
            UNIFORM_BUFFER => return self.buffer(wgpu::BufferBindingType::Uniform),
            READ_ONLY_STORAGE_BUFFER => {
                return self.buffer(wgpu::BufferBindingType::Storage { read_only: true });
            }
            _ => {}
        }
        if self.has_dynamic_offset != 0 || self.min_binding_size != 0 {
            return None;
        }
        match self.kind {
            FILTERING_SAMPLER => Some(wgpu::BindingType::Sampler(
                wgpu::SamplerBindingType::Filtering,
            )),
            FLOAT_TEXTURE_2D => Some(Self::texture(true)),
            UNFILTERABLE_FLOAT_TEXTURE_2D => Some(Self::texture(false)),
            _ => None,
        }
    }

    fn resolve(&self) -> Option<wgpu::BindGroupLayoutEntry> {
        let visibility = wgpu::ShaderStages::from_bits(self.visibility)?;
        let supported_stages = wgpu::ShaderStages::VERTEX_FRAGMENT | wgpu::ShaderStages::COMPUTE;
        if !supported_stages.contains(visibility) {
            return None;
        }
        Some(wgpu::BindGroupLayoutEntry {
            binding: self.binding,
            visibility,
            ty: self.binding_type()?,
            count: None,
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum LayoutError {
    RejectedDescriptor,
    NativeFailure,
}

/// Validate counts and null/alignment constraints before borrowing the span.
/// The caller guarantees storage for the accepted nonempty span.
unsafe fn resolve_entries(
    device: &NativeDevice,
    entries: *const BindGroupLayoutEntry,
    count: usize,
) -> Option<Vec<wgpu::BindGroupLayoutEntry>> {
    if count > device.device.limits().max_bindings_per_bind_group as usize
        || count > isize::MAX as usize / size_of::<BindGroupLayoutEntry>()
    {
        return None;
    }
    if count == 0 {
        return Some(Vec::new());
    }
    if entries.is_null() || !entries.is_aligned() {
        return None;
    }
    let entries = unsafe { std::slice::from_raw_parts(entries, count) };
    entries.iter().map(BindGroupLayoutEntry::resolve).collect()
}

fn create_scoped_layout(
    device: &wgpu::Device,
    entries: &[wgpu::BindGroupLayoutEntry],
) -> Result<wgpu::BindGroupLayout, LayoutError> {
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let allocation = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: None,
        entries,
    });
    let mut result = Ok(layout);
    for (scope, failure) in [
        (validation, LayoutError::RejectedDescriptor),
        (allocation, LayoutError::NativeFailure),
        (internal, LayoutError::NativeFailure),
    ] {
        if let Some(error) = pollster::block_on(scope.pop()) {
            eprintln!("WPE WebGPU bind group layout: {error}");
            result = Err(failure);
        }
    }
    result
}

pub(super) unsafe fn create_layout(
    device: &NativeDevice,
    entries: *const BindGroupLayoutEntry,
    count: usize,
) -> Result<NativeBindGroupLayout, LayoutError> {
    if !poll_live_device(device) {
        return Err(LayoutError::NativeFailure);
    }
    let entries = unsafe { resolve_entries(device, entries, count) }
        .ok_or(LayoutError::RejectedDescriptor)?;
    let layout = create_scoped_layout(&device.device, &entries);
    if !poll_live_device(device) {
        return Err(LayoutError::NativeFailure);
    }
    Ok(NativeBindGroupLayout {
        layout: layout?,
        identity: device.identity.clone(),
    })
}
