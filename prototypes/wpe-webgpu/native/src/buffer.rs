use super::guard::{ffi, ffi_handle, ffi_success, reject, release, scoped, span};
use super::{DeviceIdentity, NativeDevice};
use std::ops::Range;
use std::sync::mpsc;
use std::time::Duration;

const MAP_TIMEOUT: Duration = Duration::from_secs(5);
const MAP_READ: u32 = 1;
const MAP_WRITE: u32 = 2;

struct Mapping {
    mode: wgpu::MapMode,
    range: Range<u64>,
}

/// Owning buffer handle. Retains its device and queue independently of the C device handle.
pub struct NativeBuffer {
    buffer: wgpu::Buffer,
    queue: wgpu::Queue,
    device: wgpu::Device,
    identity: DeviceIdentity,
    mapping: Option<Mapping>,
    destroyed: bool,
}

fn bounded_range(offset: u64, size: u64, limit: u64) -> Option<Range<u64>> {
    let end = offset.checked_add(size)?;
    (end <= limit).then_some(offset..end)
}

fn aligned_range(offset: u64, size: u64, limit: u64, alignment: u64) -> Option<Range<u64>> {
    if !offset.is_multiple_of(alignment) || !size.is_multiple_of(wgpu::COPY_BUFFER_ALIGNMENT) {
        return None;
    }
    bounded_range(offset, size, limit)
}

impl NativeBuffer {
    pub(crate) fn for_device(&self, identity: &DeviceIdentity) -> Option<&wgpu::Buffer> {
        self.identity.owned(identity, &self.buffer)
    }

    fn create(device: &NativeDevice, size: u64, usage: u32, mapped: bool) -> Option<Self> {
        if !device.identity.is_live() {
            return None;
        }
        let Some(usage) = wgpu::BufferUsages::from_bits(usage) else {
            return reject("The buffer usage is invalid.");
        };
        let descriptor = wgpu::BufferDescriptor {
            label: None,
            size,
            usage,
            mapped_at_creation: mapped,
        };
        let buffer = scoped(&device.device, || device.device.create_buffer(&descriptor))?;
        let mapping = mapped.then_some(Mapping {
            mode: wgpu::MapMode::Write,
            range: 0..size,
        });
        Some(Self {
            buffer,
            queue: device.queue.clone(),
            device: device.device.clone(),
            identity: device.identity.clone(),
            mapping,
            destroyed: false,
        })
    }

    fn write(&self, device: &NativeDevice, offset: u64, data: &[u8]) -> Option<()> {
        let buffer = self.for_device(&device.identity)?;
        scoped(&self.device, || {
            self.queue.write_buffer(buffer, offset, data);
        })
    }

    fn wait_for_mapping(&self, mode: wgpu::MapMode, range: Range<u64>) -> bool {
        let (sender, receiver) = mpsc::channel();
        let completed = scoped(&self.device, || {
            // Flush any scheduled writes before asking to map the buffer.
            let submission = self.queue.submit([]);
            self.buffer.map_async(mode, range, move |result| {
                let _ = sender.send(result);
            });
            self.device.poll(wgpu::PollType::Wait {
                submission_index: Some(submission),
                timeout: Some(MAP_TIMEOUT),
            })
        });
        matches!(completed, Some(Ok(_))) && matches!(receiver.try_recv(), Ok(Ok(())))
    }

    fn map(&mut self, mode: wgpu::MapMode, offset: u64, size: u64) -> bool {
        if !self.identity.is_live() || self.destroyed || self.mapping.is_some() {
            return false;
        }
        let usage = match mode {
            wgpu::MapMode::Read => wgpu::BufferUsages::MAP_READ,
            wgpu::MapMode::Write => wgpu::BufferUsages::MAP_WRITE,
        };
        if !self.buffer.usage().contains(usage) {
            return false;
        }
        let Some(range) = aligned_range(offset, size, self.buffer.size(), wgpu::MAP_ALIGNMENT)
        else {
            return false;
        };
        if !self.wait_for_mapping(mode, range.clone()) {
            self.buffer.unmap();
            return false;
        }
        self.mapping = Some(Mapping { mode, range });
        true
    }

    fn mapped_range(&self, mode: wgpu::MapMode, offset: u64, size: u64) -> Option<Range<u64>> {
        if !self.identity.is_live() {
            return None;
        }
        let mapping = self.mapping.as_ref()?;
        if mapping.mode != mode || offset < mapping.range.start {
            return None;
        }
        aligned_range(offset, size, mapping.range.end, wgpu::MAP_ALIGNMENT)
    }

    fn read_mapped(&self, offset: u64, data: &mut [u8]) -> bool {
        let Some(range) = self.mapped_range(wgpu::MapMode::Read, offset, data.len() as u64) else {
            return false;
        };
        if data.is_empty() {
            return true;
        }
        let Ok(view) = self.buffer.get_mapped_range(range) else {
            return false;
        };
        data.copy_from_slice(&view);
        true
    }

    fn write_mapped(&self, offset: u64, data: &[u8]) -> bool {
        let Some(range) = self.mapped_range(wgpu::MapMode::Write, offset, data.len() as u64) else {
            return false;
        };
        if data.is_empty() {
            return true;
        }
        let Ok(mut view) = self.buffer.get_mapped_range_mut(range) else {
            return false;
        };
        view.copy_from_slice(data);
        true
    }

    fn unmap(&mut self) {
        if self.mapping.take().is_some() && self.identity.is_live() {
            self.buffer.unmap();
        }
    }

    fn destroy(&mut self) {
        if !self.destroyed {
            self.unmap();
            self.destroyed = true;
            if self.identity.is_live() {
                self.buffer.destroy();
            }
        }
    }
}

/// # Safety
/// A non-null device must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_buffer_create(
    device: *const NativeDevice,
    size: u64,
    usage: u32,
    mapped_at_creation: bool,
) -> *mut NativeBuffer {
    ffi_handle(|| {
        NativeBuffer::create(unsafe { device.as_ref() }?, size, usage, mapped_at_creation)
    })
}

/// # Safety
/// Non-null handles must be live, and the data span readable, for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_buffer_write(
    device: *const NativeDevice,
    buffer: *mut NativeBuffer,
    offset: u64,
    data: *const u8,
    size: usize,
) -> bool {
    ffi_success(|| {
        let device = unsafe { device.as_ref() }?;
        let data = unsafe { span(data, size) }?;
        unsafe { buffer.as_ref() }?.write(device, offset, data)
    })
}

/// # Safety
/// A non-null buffer must be live and serialized for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_buffer_map(
    buffer: *mut NativeBuffer,
    mode: u32,
    offset: u64,
    size: u64,
) -> bool {
    ffi(false, || {
        let mode = match mode {
            MAP_READ => wgpu::MapMode::Read,
            MAP_WRITE => wgpu::MapMode::Write,
            _ => return None,
        };
        Some(unsafe { buffer.as_mut() }?.map(mode, offset, size))
    })
}

/// # Safety
/// A non-null buffer must be live, and the destination span initialized and
/// writable, for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_buffer_read_mapped(
    buffer: *mut NativeBuffer,
    offset: u64,
    data: *mut u8,
    size: usize,
) -> bool {
    ffi(false, || {
        let buffer = unsafe { buffer.as_ref() }?;
        if size == 0 {
            return Some(buffer.read_mapped(offset, &mut []));
        }
        if data.is_null() || size > isize::MAX as usize {
            return None;
        }
        Some(buffer.read_mapped(offset, unsafe {
            std::slice::from_raw_parts_mut(data, size)
        }))
    })
}

/// # Safety
/// A non-null buffer must be live, and the data span readable, for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_buffer_write_mapped(
    buffer: *mut NativeBuffer,
    offset: u64,
    data: *const u8,
    size: usize,
) -> bool {
    ffi(false, || {
        let data = unsafe { span(data, size) }?;
        Some(unsafe { buffer.as_ref() }?.write_mapped(offset, data))
    })
}

/// # Safety
/// A non-null buffer must be live and serialized for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_buffer_unmap(buffer: *mut NativeBuffer) {
    ffi((), || {
        unsafe { buffer.as_mut() }?.unmap();
        Some(())
    });
}

/// # Safety
/// A non-null buffer must be live and serialized for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_buffer_destroy(buffer: *mut NativeBuffer) {
    ffi((), || {
        unsafe { buffer.as_mut() }?.destroy();
        Some(())
    });
}

/// # Safety
/// A non-null handle must be owned and may only be released once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_buffer_release(buffer: *mut NativeBuffer) {
    unsafe { release(buffer) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{POWER_HIGH, wpe_webgpu_adapter_create, wpe_webgpu_device_create};

    fn hardware_device() -> Box<NativeDevice> {
        let adapter = wpe_webgpu_adapter_create(POWER_HIGH, false);
        assert!(!adapter.is_null(), "physical Vulkan adapter unavailable");
        let adapter = unsafe { Box::from_raw(adapter) };
        let device = unsafe { wpe_webgpu_device_create(&*adapter) };
        assert!(!device.is_null(), "could not request a Vulkan device");
        unsafe { Box::from_raw(device) }
    }

    fn create_buffer(
        device: &NativeDevice,
        usage: wgpu::BufferUsages,
        mapped: bool,
    ) -> Box<NativeBuffer> {
        let buffer = unsafe { wpe_webgpu_buffer_create(device, 16, usage.bits(), mapped) };
        assert!(!buffer.is_null());
        unsafe { Box::from_raw(buffer) }
    }

    fn copy_to_readback(device: &NativeDevice, source: &NativeBuffer) -> Box<NativeBuffer> {
        let destination = create_buffer(
            device,
            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            false,
        );
        let mut encoder = device.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&source.buffer, 0, &destination.buffer, 0, 16);
        device.queue.submit([encoder.finish()]);
        destination
    }

    #[test]
    fn queue_write_and_read_mapping_on_hardware() {
        const BYTES: [u8; 8] = [3, 1, 4, 1, 5, 9, 2, 6];
        let device = hardware_device();
        let mut buffer = create_buffer(
            &device,
            wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            false,
        );
        assert!(unsafe {
            wpe_webgpu_buffer_write(&*device, &mut *buffer, 8, BYTES.as_ptr(), BYTES.len())
        });
        // Mapping owns its device/queue after the original wrapper is gone.
        drop(device);
        assert!(unsafe { wpe_webgpu_buffer_map(&mut *buffer, MAP_READ, 8, 8) });
        let mut result = [0; 8];
        assert!(unsafe {
            wpe_webgpu_buffer_read_mapped(&mut *buffer, 8, result.as_mut_ptr(), result.len())
        });
        assert_eq!(result, BYTES);
        unsafe { wpe_webgpu_buffer_unmap(&mut *buffer) };
        assert!(unsafe { wpe_webgpu_buffer_map(&mut *buffer, MAP_READ, 0, 8) });
        assert!(unsafe {
            wpe_webgpu_buffer_read_mapped(&mut *buffer, 0, result.as_mut_ptr(), result.len())
        });
        assert_eq!(result, [0; 8]);
        unsafe {
            wpe_webgpu_buffer_unmap(&mut *buffer);
            wpe_webgpu_buffer_destroy(&mut *buffer);
            wpe_webgpu_buffer_release(Box::into_raw(buffer));
        }
    }

    #[test]
    fn mapped_creation_and_write_mapping_on_hardware() {
        const FIRST: [u8; 16] = [7; 16];
        const SECOND: [u8; 8] = [12, 34, 56, 78, 90, 11, 22, 33];
        let device = hardware_device();
        let mut source = create_buffer(
            &device,
            wgpu::BufferUsages::MAP_WRITE | wgpu::BufferUsages::COPY_SRC,
            true,
        );
        assert!(unsafe {
            wpe_webgpu_buffer_write_mapped(&mut *source, 0, FIRST.as_ptr(), FIRST.len())
        });
        unsafe { wpe_webgpu_buffer_unmap(&mut *source) };
        assert!(unsafe { wpe_webgpu_buffer_map(&mut *source, MAP_WRITE, 8, 8) });
        assert!(unsafe {
            wpe_webgpu_buffer_write_mapped(&mut *source, 8, SECOND.as_ptr(), SECOND.len())
        });
        unsafe { wpe_webgpu_buffer_unmap(&mut *source) };

        let mut destination = copy_to_readback(&device, &source);
        assert!(unsafe { wpe_webgpu_buffer_map(&mut *destination, MAP_READ, 0, 16) });
        let mut result = [0; 16];
        assert!(unsafe {
            wpe_webgpu_buffer_read_mapped(&mut *destination, 0, result.as_mut_ptr(), result.len())
        });
        assert_eq!(&result[..8], &FIRST[..8]);
        assert_eq!(&result[8..], &SECOND);
        unsafe { wpe_webgpu_buffer_unmap(&mut *destination) };
    }
}
