pub(crate) mod compute;
pub(crate) mod pass;
pub(crate) mod pipeline;
pub(crate) mod render;

use pass::NativeQuerySet;

use super::buffer::NativeBuffer;
use super::dmabuf::PresentState;
use super::guard::{ffi_handle, ffi_success, release, scoped, span};
use super::texture::{BufferLayout, Extent, TextureCopy};
use super::{DeviceIdentity, NativeDevice};
use crate::guard::reject;
use std::collections::HashSet;
use std::sync::Arc;

struct PresentUse {
    target: Arc<PresentState>,
    writes_color: bool,
}

pub struct NativeCommandEncoder {
    encoder: Option<wgpu::CommandEncoder>,
    device: wgpu::Device,
    identity: DeviceIdentity,
    present_targets: Vec<PresentUse>,
}

pub struct NativeCommandBuffer {
    buffer: Option<wgpu::CommandBuffer>,
    identity: DeviceIdentity,
    present_targets: Vec<PresentUse>,
}

impl NativeCommandEncoder {
    fn create(device: &NativeDevice) -> Option<Self> {
        if !device.identity.is_live() {
            return None;
        }
        let encoder = scoped(&device.device, || {
            device.device.create_command_encoder(&Default::default())
        })?;
        Some(Self {
            encoder: Some(encoder),
            device: device.device.clone(),
            identity: device.identity.clone(),
            present_targets: Vec::new(),
        })
    }

    // A backend validation failure may invalidate the encoder; never reuse it.
    fn record<T>(&mut self, operation: impl FnOnce(&mut wgpu::CommandEncoder) -> T) -> Option<T> {
        let mut encoder = self.encoder.take()?;
        if !self.identity.is_live() {
            return None;
        }
        let result = scoped(&self.device, || operation(&mut encoder))?;
        self.encoder = Some(encoder);
        Some(result)
    }

    fn finish(&mut self) -> Option<NativeCommandBuffer> {
        let encoder = self.encoder.take()?;
        if !self.identity.is_live() {
            return None;
        }
        let buffer = scoped(&self.device, || encoder.finish())?;
        Some(NativeCommandBuffer {
            buffer: Some(buffer),
            identity: self.identity.clone(),
            present_targets: std::mem::take(&mut self.present_targets),
        })
    }

    fn track_present_use(&mut self, target: Option<&Arc<PresentState>>, writes_color: bool) {
        let Some(target) = target else {
            return;
        };
        if let Some(usage) = self
            .present_targets
            .iter_mut()
            .find(|usage| Arc::ptr_eq(&usage.target, target))
        {
            usage.writes_color |= writes_color;
        } else {
            self.present_targets.push(PresentUse {
                target: Arc::clone(target),
                writes_color,
            });
        }
    }
}

/// # Safety
/// A non-null device must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_command_encoder_create(
    device: *const NativeDevice,
) -> *mut NativeCommandEncoder {
    ffi_handle(|| NativeCommandEncoder::create(unsafe { device.as_ref() }?))
}

/// # Safety
/// All non-null handles must be live and serialized for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_command_encoder_copy_buffer_to_buffer(
    encoder: *mut NativeCommandEncoder,
    source: *const NativeBuffer,
    source_offset: u64,
    destination: *const NativeBuffer,
    destination_offset: u64,
    size: u64,
) -> bool {
    ffi_success(|| {
        let encoder = unsafe { encoder.as_mut() }?;
        let source = unsafe { source.as_ref() }?.for_device(&encoder.identity)?;
        let destination = unsafe { destination.as_ref() }?.for_device(&encoder.identity)?;
        encoder.record(|commands| {
            commands.copy_buffer_to_buffer(
                source,
                source_offset,
                destination,
                destination_offset,
                size,
            );
        })
    })
}

/// # Safety
/// All non-null handles must be live and serialized for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_command_encoder_clear_buffer(
    encoder: *mut NativeCommandEncoder,
    buffer: *const NativeBuffer,
    offset: u64,
    size: u64,
    has_size: bool,
) -> bool {
    ffi_success(|| {
        let encoder = unsafe { encoder.as_mut() }?;
        let buffer = unsafe { buffer.as_ref() }?.for_device(&encoder.identity)?;
        encoder.record(|commands| {
            commands.clear_buffer(buffer, offset, has_size.then_some(size));
        })
    })
}

/// # Safety
/// All non-null pointers must be live and serialized for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_command_encoder_copy_texture_to_texture(
    encoder: *mut NativeCommandEncoder,
    source: *const TextureCopy,
    destination: *const TextureCopy,
    extent: *const Extent,
) -> bool {
    ffi_success(|| {
        let encoder = unsafe { encoder.as_mut() }?;
        let source = unsafe { source.as_ref() }?;
        let input = unsafe { source.resolve(&encoder.identity) }?;
        let output = unsafe { destination.as_ref()?.resolve(&encoder.identity) }?;
        let extent = unsafe { extent.as_ref() }?.native();
        encoder.record(|commands| commands.copy_texture_to_texture(input, output, extent))?;
        encoder.track_present_use(unsafe { source.texture() }?.present_state(), false);
        Some(())
    })
}

/// # Safety
/// All non-null pointers must be live and serialized for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_command_encoder_copy_texture_to_buffer(
    encoder: *mut NativeCommandEncoder,
    source: *const TextureCopy,
    destination: *const NativeBuffer,
    layout: *const BufferLayout,
    extent: *const Extent,
) -> bool {
    ffi_success(|| {
        let encoder = unsafe { encoder.as_mut() }?;
        let source = unsafe { source.as_ref() }?;
        let input = unsafe { source.resolve(&encoder.identity) }?;
        let output = wgpu::TexelCopyBufferInfo {
            buffer: unsafe { destination.as_ref() }?.for_device(&encoder.identity)?,
            layout: unsafe { layout.as_ref() }?.native(),
        };
        let extent = unsafe { extent.as_ref() }?.native();
        encoder.record(|commands| commands.copy_texture_to_buffer(input, output, extent))?;
        encoder.track_present_use(unsafe { source.texture() }?.present_state(), false);
        Some(())
    })
}

/// # Safety
/// All non-null pointers must be live and serialized for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_command_encoder_copy_buffer_to_texture(
    encoder: *mut NativeCommandEncoder,
    source: *const NativeBuffer,
    layout: *const BufferLayout,
    destination: *const TextureCopy,
    extent: *const Extent,
) -> bool {
    ffi_success(|| {
        let encoder = unsafe { encoder.as_mut() }?;
        let input = wgpu::TexelCopyBufferInfo {
            buffer: unsafe { source.as_ref() }?.for_device(&encoder.identity)?,
            layout: unsafe { layout.as_ref() }?.native(),
        };
        let output = unsafe { destination.as_ref()?.resolve(&encoder.identity) }?;
        let extent = unsafe { extent.as_ref() }?.native();
        encoder.record(|commands| commands.copy_buffer_to_texture(input, output, extent))
    })
}

/// # Safety
/// All non-null handles must be live and serialized for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_command_encoder_resolve_query_set(
    encoder: *mut NativeCommandEncoder,
    queries: *const NativeQuerySet,
    first: u32,
    count: u32,
    destination: *const NativeBuffer,
    offset: u64,
) -> bool {
    ffi_success(|| {
        let encoder = unsafe { encoder.as_mut() }?;
        let queries = unsafe { queries.as_ref() }?.for_device(&encoder.identity)?;
        let destination = unsafe { destination.as_ref() }?.for_device(&encoder.identity)?;
        let range = first..first.saturating_add(count);
        encoder.record(|commands| {
            commands.resolve_query_set(queries, range, destination, offset);
        })
    })
}

/// # Safety
/// A non-null encoder must be live and serialized for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_command_encoder_finish(
    encoder: *mut NativeCommandEncoder,
) -> *mut NativeCommandBuffer {
    ffi_handle(|| unsafe { encoder.as_mut() }?.finish())
}

unsafe fn validate_list(
    identity: &DeviceIdentity,
    handles: &[*mut NativeCommandBuffer],
) -> Option<()> {
    if !identity.is_live() {
        return None;
    }
    let mut seen = HashSet::with_capacity(handles.len());
    for &handle in handles {
        let buffer = unsafe { handle.as_ref() }?;
        buffer.identity.owned(identity, buffer)?;
        if !seen.insert(handle) || buffer.buffer.is_none() {
            return reject("A command buffer can be submitted only once.");
        }
        if !buffer
            .present_targets
            .iter()
            .all(|usage| usage.target.can_submit())
        {
            return reject("The canvas texture of a command buffer has expired.");
        }
    }
    Some(())
}

unsafe fn submit_list(device: &NativeDevice, handles: &[*mut NativeCommandBuffer]) -> Option<()> {
    // No handles are changed until every list entry has passed validation.
    unsafe { validate_list(&device.identity, handles) }?;
    let buffers = handles
        .iter()
        .map(|&handle| unsafe { handle.as_mut() }?.buffer.take());
    let buffers = buffers.collect::<Option<Vec<_>>>()?;
    // wgpu validates all resource lifetimes and mapping states before scheduling
    // any commands. On backend rejection all command buffers are invalidated.
    scoped(&device.device, || device.queue.submit(buffers))?;
    for &handle in handles {
        for usage in &unsafe { &*handle }.present_targets {
            if usage.writes_color {
                usage.target.did_submit();
            }
        }
    }
    Some(())
}

/// # Safety
/// The device must be live and the span must hold count live handles.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_queue_submit(
    device: *const NativeDevice,
    buffers: *const *mut NativeCommandBuffer,
    count: usize,
) -> bool {
    ffi_success(|| {
        let device = unsafe { device.as_ref() }?;
        let handles = unsafe { span(buffers, count) }?;
        unsafe { submit_list(device, handles) }
    })
}

/// # Safety
/// A non-null handle must be owned and may only be released once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_command_encoder_release(encoder: *mut NativeCommandEncoder) {
    unsafe { release(encoder) };
}

/// # Safety
/// A non-null handle must be owned and may only be released once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_command_buffer_release(buffer: *mut NativeCommandBuffer) {
    unsafe { release(buffer) };
}

#[cfg(test)]
mod tests;
