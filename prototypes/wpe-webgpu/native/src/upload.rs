use super::NativeDevice;
use super::guard::{ffi_success, scoped, span};
use super::texture::{BufferLayout, Extent, TextureCopy};

/// Queue writes allow unaligned source offsets and row pitches. wgpu checks the
/// region and the layout, and copies the caller's bytes during this call.
///
/// # Safety
/// Non-null pointers must be live, and the data span readable, for the call.
/// Serialize related operations.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_queue_write_texture(
    device: *const NativeDevice,
    destination: *const TextureCopy,
    data: *const u8,
    data_size: usize,
    layout: *const BufferLayout,
    extent: *const Extent,
) -> bool {
    ffi_success(|| {
        let device = unsafe { device.as_ref() }?;
        let destination = unsafe { destination.as_ref()?.resolve(&device.identity) }?;
        let data = unsafe { span(data, data_size) }?;
        let layout = unsafe { layout.as_ref() }?.native();
        let extent = unsafe { extent.as_ref() }?.native();
        scoped(&device.device, || {
            device
                .queue
                .write_texture(destination, data, layout, extent);
        })
    })
}
