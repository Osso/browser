use super::NativeCommandEncoder;
use super::pipeline::{NativeBindGroup, NativeComputePipeline};
use crate::DeviceIdentity;
use crate::buffer::NativeBuffer;
use crate::guard::{ffi_handle, ffi_success, reject, release, scoped, span};

pub struct NativeComputePass {
    pass: Option<wgpu::ComputePass<'static>>,
    device: wgpu::Device,
    identity: DeviceIdentity,
}

/// # Safety
/// A non-null pass must be live and serialized for the call.
unsafe fn with_pass(
    pass: *mut NativeComputePass,
    operation: impl FnOnce(&mut wgpu::ComputePass<'static>, &DeviceIdentity) -> Option<()>,
) -> bool {
    ffi_success(|| {
        let pass = unsafe { pass.as_mut() }?;
        let Some(native) = &mut pass.pass else {
            return reject("The compute pass has ended.");
        };
        operation(native, &pass.identity)
    })
}

/// # Safety
/// A non-null encoder must be live and serialized for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_compute_pass_begin(
    encoder: *mut NativeCommandEncoder,
) -> *mut NativeComputePass {
    ffi_handle(|| {
        let encoder = unsafe { encoder.as_mut() }?;
        let pass = encoder.record(|commands| {
            commands
                .begin_compute_pass(&Default::default())
                .forget_lifetime()
        })?;
        Some(NativeComputePass {
            pass: Some(pass),
            device: encoder.device.clone(),
            identity: encoder.identity.clone(),
        })
    })
}

/// # Safety
/// Non-null handles must be live and serialized for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_compute_pass_set_pipeline(
    pass: *mut NativeComputePass,
    pipeline: *const NativeComputePipeline,
) -> bool {
    unsafe {
        with_pass(pass, |pass, identity| {
            pass.set_pipeline(pipeline.as_ref()?.for_device(identity)?);
            Some(())
        })
    }
}

/// # Safety
/// Non-null handles must be live, and the offsets span valid, for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_compute_pass_set_bind_group(
    pass: *mut NativeComputePass,
    index: u32,
    group: *const NativeBindGroup,
    offsets: *const u32,
    count: usize,
) -> bool {
    unsafe {
        with_pass(pass, |pass, identity| {
            let group = match group.as_ref() {
                Some(group) => Some(group.for_device(identity)?),
                None => None,
            };
            pass.set_bind_group(index, group, span(offsets, count)?);
            Some(())
        })
    }
}

/// # Safety
/// A non-null pass must be live and serialized for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_compute_pass_dispatch(
    pass: *mut NativeComputePass,
    x: u32,
    y: u32,
    z: u32,
) -> bool {
    unsafe {
        with_pass(pass, |pass, _| {
            pass.dispatch_workgroups(x, y, z);
            Some(())
        })
    }
}

/// # Safety
/// Non-null handles must be live and serialized for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_compute_pass_dispatch_indirect(
    pass: *mut NativeComputePass,
    buffer: *const NativeBuffer,
    offset: u64,
) -> bool {
    unsafe {
        with_pass(pass, |pass, identity| {
            pass.dispatch_workgroups_indirect(buffer.as_ref()?.for_device(identity)?, offset);
            Some(())
        })
    }
}

/// # Safety
/// A non-null pass must be live and serialized for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_compute_pass_end(pass: *mut NativeComputePass) -> bool {
    ffi_success(|| {
        let pass = unsafe { pass.as_mut() }?;
        let Some(native) = pass.pass.take() else {
            return reject("The compute pass has ended.");
        };
        scoped(&pass.device, || drop(native))
    })
}

/// # Safety
/// A non-null handle must be owned and may only be released once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_compute_pass_release(pass: *mut NativeComputePass) {
    unsafe { release(pass) };
}
