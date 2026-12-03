use super::{DeviceIdentity, NativeDevice};
use std::ops::Range;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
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
    if offset % alignment != 0 || size % wgpu::COPY_BUFFER_ALIGNMENT != 0 {
        return None;
    }
    bounded_range(offset, size, limit)
}

fn with_error_scopes<T>(device: &wgpu::Device, operation: impl FnOnce() -> T) -> Option<T> {
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let allocation = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let result = operation();
    let errors = [validation.pop(), allocation.pop(), internal.pop()];
    let mut succeeded = true;
    for error in errors {
        if let Some(error) = pollster::block_on(error) {
            eprintln!("WPE WebGPU buffer: {error}");
            succeeded = false;
        }
    }
    succeeded.then_some(result)
}

// Do not unwind across the C boundary if a backend unexpectedly panics.
fn ffi<T>(default: T, operation: impl FnOnce() -> T) -> T {
    match catch_unwind(AssertUnwindSafe(operation)) {
        Ok(result) => result,
        Err(payload) => {
            std::mem::forget(payload);
            default
        }
    }
}

impl NativeBuffer {
    pub(crate) fn copy_buffer(
        &self,
        identity: &DeviceIdentity,
        usage: wgpu::BufferUsages,
    ) -> Option<&wgpu::Buffer> {
        let buffer = self.for_device(identity)?;
        buffer.usage().contains(usage).then_some(buffer)
    }

    pub(crate) fn for_device(&self, identity: &DeviceIdentity) -> Option<&wgpu::Buffer> {
        if self.destroyed || self.mapping.is_some() {
            return None;
        }
        self.identity
            .same_live_device(identity)
            .then_some(&self.buffer)
    }

    fn create(device: &NativeDevice, size: u64, usage: u32, mapped: bool) -> Option<Self> {
        if !device.identity.is_live() {
            return None;
        }
        let usage = wgpu::BufferUsages::from_bits(usage)?;
        let descriptor = wgpu::BufferDescriptor {
            label: None,
            size,
            usage,
            mapped_at_creation: mapped,
        };
        let buffer =
            with_error_scopes(&device.device, || device.device.create_buffer(&descriptor))?;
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

    fn write(&self, device: &NativeDevice, offset: u64, data: &[u8]) -> bool {
        if self
            .copy_buffer(&device.identity, wgpu::BufferUsages::COPY_DST)
            .is_none()
        {
            return false;
        }
        let size = data.len() as u64;
        if aligned_range(
            offset,
            size,
            self.buffer.size(),
            wgpu::COPY_BUFFER_ALIGNMENT,
        )
        .is_none()
        {
            return false;
        }
        with_error_scopes(&self.device, || {
            self.queue.write_buffer(&self.buffer, offset, data)
        })
        .is_some()
    }

    fn wait_for_mapping(&self, mode: wgpu::MapMode, range: Range<u64>) -> bool {
        let (sender, receiver) = mpsc::channel();
        let completed = with_error_scopes(&self.device, || {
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

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_buffer_create(
    device: *const NativeDevice,
    size: u64,
    usage: u32,
    mapped_at_creation: bool,
) -> *mut NativeBuffer {
    ffi(ptr::null_mut(), || {
        let Some(device) = (unsafe { device.as_ref() }) else {
            return ptr::null_mut();
        };
        match NativeBuffer::create(device, size, usage, mapped_at_creation) {
            Some(buffer) => Box::into_raw(Box::new(buffer)),
            None => ptr::null_mut(),
        }
    })
}

// All pointer/length ABI pairs refer to caller-owned memory for this call only.
unsafe fn input_bytes<'a>(data: *const u8, size: usize) -> Option<&'a [u8]> {
    if size == 0 {
        return Some(&[]);
    }
    if data.is_null() || size > isize::MAX as usize {
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts(data, size) })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_buffer_write(
    device: *const NativeDevice,
    buffer: *mut NativeBuffer,
    offset: u64,
    data: *const u8,
    size: usize,
) -> bool {
    ffi(false, || {
        let Some(device) = (unsafe { device.as_ref() }) else {
            return false;
        };
        let Some(buffer) = (unsafe { buffer.as_ref() }) else {
            return false;
        };
        let Some(data) = (unsafe { input_bytes(data, size) }) else {
            return false;
        };
        buffer.write(device, offset, data)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_buffer_map(
    buffer: *mut NativeBuffer,
    mode: u32,
    offset: u64,
    size: u64,
) -> bool {
    ffi(false, || {
        let Some(buffer) = (unsafe { buffer.as_mut() }) else {
            return false;
        };
        let mode = match mode {
            MAP_READ => wgpu::MapMode::Read,
            MAP_WRITE => wgpu::MapMode::Write,
            _ => return false,
        };
        buffer.map(mode, offset, size)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_buffer_read_mapped(
    buffer: *mut NativeBuffer,
    offset: u64,
    data: *mut u8,
    size: usize,
) -> bool {
    ffi(false, || {
        let Some(buffer) = (unsafe { buffer.as_ref() }) else {
            return false;
        };
        if size == 0 {
            return buffer.read_mapped(offset, &mut []);
        }
        if data.is_null() || size > isize::MAX as usize {
            return false;
        }
        // The ABI requires initialized destination storage.
        buffer.read_mapped(offset, unsafe {
            std::slice::from_raw_parts_mut(data, size)
        })
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_buffer_write_mapped(
    buffer: *mut NativeBuffer,
    offset: u64,
    data: *const u8,
    size: usize,
) -> bool {
    ffi(false, || {
        let Some(buffer) = (unsafe { buffer.as_ref() }) else {
            return false;
        };
        let Some(data) = (unsafe { input_bytes(data, size) }) else {
            return false;
        };
        buffer.write_mapped(offset, data)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_buffer_unmap(buffer: *mut NativeBuffer) {
    ffi((), || {
        if let Some(buffer) = unsafe { buffer.as_mut() } {
            buffer.unmap();
        }
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_buffer_destroy(buffer: *mut NativeBuffer) {
    ffi((), || {
        if let Some(buffer) = unsafe { buffer.as_mut() } {
            buffer.destroy();
        }
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_buffer_release(buffer: *mut NativeBuffer) {
    if !buffer.is_null() {
        ffi((), || drop(unsafe { Box::from_raw(buffer) }));
    }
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
