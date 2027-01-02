use super::NativeBindGroupLayout;
use crate::buffer::NativeBuffer;
use crate::guard::{create, ffi_handle, reject, release, span};
use crate::sampler::NativeSampler;
use crate::texture::NativeTextureView;
use crate::{DeviceIdentity, NativeDevice};

/// Owns the native group, which retains its layout and binding resources.
pub struct NativeBindGroup {
    group: wgpu::BindGroup,
    identity: DeviceIdentity,
}

impl NativeBindGroup {
    pub(crate) fn for_device(&self, identity: &DeviceIdentity) -> Option<&wgpu::BindGroup> {
        self.identity.owned(identity, &self.group)
    }
}

/// Matches wpe_webgpu_bind_group_entry. One resource pointer is not null.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct BindGroupEntry {
    pub binding: u32,
    pub buffer: *const NativeBuffer,
    pub offset: u64,
    pub size: u64,
    pub has_size: bool,
    pub texture_view: *const NativeTextureView,
    pub sampler: *const NativeSampler,
}

impl BindGroupEntry {
    fn buffer_binding<'a>(&self, buffer: &'a wgpu::Buffer) -> Option<wgpu::BindingResource<'a>> {
        let size = if self.has_size {
            self.size
        } else {
            buffer.size().saturating_sub(self.offset)
        };
        // wgpu reads a missing size as "the rest of the buffer".
        let Some(size) = wgpu::BufferSize::new(size) else {
            return reject("The buffer binding is empty.");
        };
        Some(wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer,
            offset: self.offset,
            size: Some(size),
        }))
    }

    unsafe fn resource(&self, identity: &DeviceIdentity) -> Option<wgpu::BindingResource<'_>> {
        if let Some(buffer) = unsafe { self.buffer.as_ref() } {
            return self.buffer_binding(buffer.for_device(identity)?);
        }
        if let Some(view) = unsafe { self.texture_view.as_ref() } {
            let view = view.for_device(identity)?;
            return Some(wgpu::BindingResource::TextureView(view));
        }
        let Some(sampler) = (unsafe { self.sampler.as_ref() }) else {
            return reject("The binding has no valid resource.");
        };
        Some(wgpu::BindingResource::Sampler(
            sampler.for_device(identity)?,
        ))
    }

    unsafe fn resolve(&self, identity: &DeviceIdentity) -> Option<wgpu::BindGroupEntry<'_>> {
        Some(wgpu::BindGroupEntry {
            binding: self.binding,
            resource: unsafe { self.resource(identity) }?,
        })
    }
}

/// # Safety
/// Non-null device, layout and resource handles must remain valid and borrowed
/// for the call, and the span must hold count entries.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_bind_group_create(
    device: *const NativeDevice,
    layout: *const NativeBindGroupLayout,
    entries: *const BindGroupEntry,
    count: usize,
) -> *mut NativeBindGroup {
    ffi_handle(|| {
        let device = unsafe { device.as_ref() }?;
        let layout = unsafe { layout.as_ref() }?.for_device(&device.identity)?;
        let entries = unsafe { span(entries, count) }?
            .iter()
            .map(|entry| unsafe { entry.resolve(&device.identity) })
            .collect::<Option<Vec<_>>>()?;
        let group = create(device, || {
            device.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout,
                entries: &entries,
            })
        })?;
        Some(NativeBindGroup {
            group,
            identity: device.identity.clone(),
        })
    })
}

/// # Safety
/// A non-null handle must be owned and may only be released once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_bind_group_release(group: *mut NativeBindGroup) {
    unsafe { release(group) };
}
