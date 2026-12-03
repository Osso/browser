mod pass;
mod pipeline;

#[cfg(test)]
pub(crate) use pipeline::{
    wpe_webgpu_command_encoder_draw, wpe_webgpu_render_pipeline_create,
    wpe_webgpu_render_pipeline_release,
};

use super::buffer::NativeBuffer;
use super::dmabuf::PresentState;
use super::texture::{NativeTexture, NativeTextureView};
use super::{DeviceIdentity, NativeDevice};
use std::collections::HashSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::Arc;

struct PresentUse {
    target: Arc<PresentState>,
    writes_color: bool,
}

pub struct NativeCommandEncoder {
    pass_identity: Arc<()>,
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

fn with_error_scopes<T>(device: &wgpu::Device, operation: impl FnOnce() -> T) -> Option<T> {
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let allocation = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let result = operation();
    let mut succeeded = true;
    for error in [validation.pop(), allocation.pop(), internal.pop()] {
        if let Some(error) = pollster::block_on(error) {
            eprintln!("WPE WebGPU command: {error}");
            succeeded = false;
        }
    }
    succeeded.then_some(result)
}

fn ffi<T>(default: T, operation: impl FnOnce() -> Option<T>) -> T {
    match catch_unwind(AssertUnwindSafe(operation)) {
        Ok(result) => result.unwrap_or(default),
        Err(payload) => {
            eprintln!("WPE WebGPU command: native operation panicked");
            std::mem::forget(payload);
            default
        }
    }
}

fn ffi_success(operation: impl FnOnce() -> Option<()>) -> bool {
    ffi(false, || operation().map(|()| true))
}

fn ffi_handle<T>(operation: impl FnOnce() -> Option<T>) -> *mut T {
    ffi(ptr::null_mut(), || {
        operation().map(|handle| Box::into_raw(Box::new(handle)))
    })
}

impl NativeCommandEncoder {
    fn create(device: &NativeDevice) -> Option<Self> {
        if !device.identity.is_live() {
            return None;
        }
        let encoder = with_error_scopes(&device.device, || {
            device.device.create_command_encoder(&Default::default())
        })?;
        Some(Self {
            pass_identity: Arc::new(()),
            encoder: Some(encoder),
            device: device.device.clone(),
            identity: device.identity.clone(),
            present_targets: Vec::new(),
        })
    }

    // A backend validation failure may invalidate the encoder; never reuse it.
    fn record(&mut self, operation: impl FnOnce(&mut wgpu::CommandEncoder)) -> Option<()> {
        let mut encoder = self.encoder.take()?;
        if !self.identity.is_live() {
            return None;
        }
        with_error_scopes(&self.device, || operation(&mut encoder))?;
        self.encoder = Some(encoder);
        Some(())
    }

    fn finish(&mut self) -> Option<NativeCommandBuffer> {
        let encoder = self.encoder.take()?;
        if !self.identity.is_live() {
            return None;
        }
        let buffer = with_error_scopes(&self.device, || encoder.finish())?;
        Some(NativeCommandBuffer {
            buffer: Some(buffer),
            identity: self.identity.clone(),
            present_targets: std::mem::take(&mut self.present_targets),
        })
    }

    fn copy_buffer_to_buffer(
        &mut self,
        source: &NativeBuffer,
        source_offset: u64,
        destination: &NativeBuffer,
        destination_offset: u64,
        size: u64,
    ) -> Option<()> {
        let source = source.copy_buffer(&self.identity, wgpu::BufferUsages::COPY_SRC)?;
        let destination = destination.copy_buffer(&self.identity, wgpu::BufferUsages::COPY_DST)?;
        if source == destination || !copy_range_valid(source, source_offset, size) {
            return None;
        }
        if !copy_range_valid(destination, destination_offset, size) {
            return None;
        }
        self.record(|encoder| {
            encoder.copy_buffer_to_buffer(
                source,
                source_offset,
                destination,
                destination_offset,
                size,
            );
        })
    }

    fn clear_color(&mut self, view: &NativeTextureView, channels: [f64; 4]) -> Option<()> {
        let target = view.present_state();
        let view = view.attachment(&self.identity)?;
        if !channels.iter().all(|channel| channel.is_finite()) {
            return None;
        }
        let [r, g, b, a] = channels;
        let attachment = wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                store: wgpu::StoreOp::Store,
            },
        };
        self.record_stored_color(target, |encoder| {
            let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(attachment)],
                ..Default::default()
            });
        })
    }

    fn record_stored_color(
        &mut self,
        target: Option<&Arc<PresentState>>,
        operation: impl FnOnce(&mut wgpu::CommandEncoder),
    ) -> Option<()> {
        self.record(operation)?;
        self.track_present_use(target, true);
        Some(())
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

    fn copy_texture_to_buffer(
        &mut self,
        source: &NativeTexture,
        destination: &NativeBuffer,
        region: TextureCopyRegion,
        layout: wgpu::TexelCopyBufferLayout,
    ) -> Option<()> {
        let target = source.present_state();
        let source = source.for_device(&self.identity, wgpu::TextureUsages::COPY_SRC)?;
        let destination = destination.copy_buffer(&self.identity, wgpu::BufferUsages::COPY_DST)?;
        if !region.fits(source.size()) {
            return None;
        }
        let texel_bytes = source.format().block_copy_size(None)?;
        if layout.offset % u64::from(texel_bytes) != 0 {
            return None;
        }
        let size = texture_copy_size(region.extent, layout.bytes_per_row, texel_bytes)?;
        if !copy_range_valid(destination, layout.offset, size) {
            return None;
        }
        let image = wgpu::TexelCopyTextureInfo {
            origin: region.origin,
            ..source.as_image_copy()
        };
        self.record(|encoder| {
            encoder.copy_texture_to_buffer(
                image,
                wgpu::TexelCopyBufferInfo {
                    buffer: destination,
                    layout,
                },
                region.extent,
            );
        })?;
        self.track_present_use(target, false);
        Some(())
    }
}

fn copy_range_valid(buffer: &wgpu::Buffer, offset: u64, size: u64) -> bool {
    let alignment = wgpu::COPY_BUFFER_ALIGNMENT;
    if offset % alignment != 0 || size % alignment != 0 {
        return false;
    }
    offset
        .checked_add(size)
        .is_some_and(|end| end <= buffer.size())
}

struct TextureCopyRegion {
    origin: wgpu::Origin3d,
    extent: wgpu::Extent3d,
}

impl TextureCopyRegion {
    fn fits(&self, texture: wgpu::Extent3d) -> bool {
        let horizontal = self.origin.x.checked_add(self.extent.width);
        let vertical = self.origin.y.checked_add(self.extent.height);
        let width_valid = horizontal.is_some_and(|end| end <= texture.width);
        let height_valid = vertical.is_some_and(|end| end <= texture.height);
        width_valid && height_valid
    }
}

fn texture_copy_size(
    extent: wgpu::Extent3d,
    bytes_per_row: Option<u32>,
    texel_bytes: u32,
) -> Option<u64> {
    let row_bytes = extent.width.checked_mul(texel_bytes)?;
    if row_bytes == 0 || extent.height == 0 {
        return None;
    }
    let Some(stride) = bytes_per_row else {
        return (extent.height == 1).then_some(u64::from(row_bytes));
    };
    if stride < row_bytes || stride % wgpu::COPY_BYTES_PER_ROW_ALIGNMENT != 0 {
        return None;
    }
    let preceding_rows = u64::from(extent.height - 1);
    Some(preceding_rows * u64::from(stride) + u64::from(row_bytes))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_command_encoder_create(
    device: *const NativeDevice,
) -> *mut NativeCommandEncoder {
    ffi_handle(|| NativeCommandEncoder::create(unsafe { device.as_ref() }?))
}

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
        let source = unsafe { source.as_ref() }?;
        let destination = unsafe { destination.as_ref() }?;
        encoder.copy_buffer_to_buffer(source, source_offset, destination, destination_offset, size)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_command_encoder_clear_color(
    encoder: *mut NativeCommandEncoder,
    view: *const NativeTextureView,
    r: f64,
    g: f64,
    b: f64,
    a: f64,
) -> bool {
    ffi_success(|| {
        let encoder = unsafe { encoder.as_mut() }?;
        let view = unsafe { view.as_ref() }?;
        encoder.clear_color(view, [r, g, b, a])
    })
}

/// # Safety
/// All non-null handles must be live and serialized for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_command_encoder_copy_texture_to_texture(
    encoder: *mut NativeCommandEncoder,
    source: *const NativeTexture,
    destination: *const NativeTexture,
    sx: u32,
    sy: u32,
    dx: u32,
    dy: u32,
    width: u32,
    height: u32,
) -> bool {
    ffi_success(|| {
        let encoder = unsafe { encoder.as_mut() }?;
        let source = unsafe { source.as_ref() }?;
        let target = source.present_state();
        let source = source.for_device(&encoder.identity, wgpu::TextureUsages::COPY_SRC)?;
        let destination = unsafe { destination.as_ref() }?
            .for_device(&encoder.identity, wgpu::TextureUsages::COPY_DST)?;
        let extent = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let region = |x, y| TextureCopyRegion {
            origin: wgpu::Origin3d { x, y, z: 0 },
            extent,
        };
        let from = region(sx, sy);
        let to = region(dx, dy);
        if !from.fits(source.size())
            || !to.fits(destination.size())
            || source == destination
            || source.format().remove_srgb_suffix() != destination.format().remove_srgb_suffix()
        {
            return None;
        }
        let input = wgpu::TexelCopyTextureInfo {
            origin: from.origin,
            ..source.as_image_copy()
        };
        let output = wgpu::TexelCopyTextureInfo {
            origin: to.origin,
            ..destination.as_image_copy()
        };
        encoder.record(|commands| commands.copy_texture_to_texture(input, output, extent))?;
        encoder.track_present_use(target, false);
        Some(())
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_command_encoder_copy_texture_to_buffer(
    encoder: *mut NativeCommandEncoder,
    source: *const NativeTexture,
    destination: *const NativeBuffer,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    offset: u64,
    bytes_per_row: u32,
) -> bool {
    ffi_success(|| {
        let encoder = unsafe { encoder.as_mut() }?;
        let source = unsafe { source.as_ref() }?;
        let destination = unsafe { destination.as_ref() }?;
        let region = TextureCopyRegion {
            origin: wgpu::Origin3d { x, y, z: 0 },
            extent: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        };
        let layout = wgpu::TexelCopyBufferLayout {
            offset,
            bytes_per_row: (bytes_per_row != 0).then_some(bytes_per_row),
            rows_per_image: None,
        };
        encoder.copy_texture_to_buffer(source, destination, region, layout)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_command_encoder_finish(
    encoder: *mut NativeCommandEncoder,
) -> *mut NativeCommandBuffer {
    ffi_handle(|| unsafe { encoder.as_mut() }?.finish())
}

unsafe fn command_list<'a>(
    buffers: *const *mut NativeCommandBuffer,
    count: usize,
) -> Option<&'a [*mut NativeCommandBuffer]> {
    if count == 0 {
        return Some(&[]);
    }
    if buffers.is_null() || count > isize::MAX as usize / size_of::<*mut NativeCommandBuffer>() {
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts(buffers, count) })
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
        if !seen.insert(handle)
            || !buffer.identity.same_live_device(identity)
            || buffer.buffer.is_none()
            || buffer
                .present_targets
                .iter()
                .any(|usage| !usage.target.can_submit())
        {
            return None;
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
    with_error_scopes(&device.device, || device.queue.submit(buffers))?;
    for &handle in handles {
        for usage in &unsafe { &*handle }.present_targets {
            if usage.writes_color {
                usage.target.did_submit();
            }
        }
    }
    Some(())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_queue_submit(
    device: *const NativeDevice,
    buffers: *const *mut NativeCommandBuffer,
    count: usize,
) -> bool {
    ffi_success(|| {
        let device = unsafe { device.as_ref() }?;
        let handles = unsafe { command_list(buffers, count) }?;
        unsafe { submit_list(device, handles) }
    })
}

unsafe fn release<T>(handle: *mut T) {
    if !handle.is_null() {
        ffi((), || {
            drop(unsafe { Box::from_raw(handle) });
            Some(())
        });
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_command_encoder_release(encoder: *mut NativeCommandEncoder) {
    unsafe { release(encoder) };
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_command_buffer_release(buffer: *mut NativeCommandBuffer) {
    unsafe { release(buffer) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::buffer::*;
    use crate::texture::*;
    use crate::{POWER_HIGH, wpe_webgpu_adapter_create, wpe_webgpu_device_create};

    const WIDTH: u32 = 3;
    const HEIGHT: u32 = 2;
    const STRIDE: u32 = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    const IMAGE_BYTES: u64 = (STRIDE + WIDTH * 4) as u64;
    const COLOR_A: [u8; 4] = [27, 91, 177, 233];
    const COLOR_B: [u8; 4] = [200, 17, 53, 129];
    const RGBA8: u32 = 1;
    const BGRA8: u32 = 2;
    const READBACK: wgpu::BufferUsages =
        wgpu::BufferUsages::COPY_DST.union(wgpu::BufferUsages::MAP_READ);
    const COPY_BOTH: wgpu::BufferUsages =
        wgpu::BufferUsages::COPY_DST.union(wgpu::BufferUsages::COPY_SRC);

    fn hardware_device() -> Box<NativeDevice> {
        let adapter = wpe_webgpu_adapter_create(POWER_HIGH, false);
        assert!(!adapter.is_null(), "physical Vulkan adapter unavailable");
        let adapter = unsafe { Box::from_raw(adapter) };
        let device = unsafe { wpe_webgpu_device_create(&*adapter) };
        assert!(!device.is_null(), "could not request Vulkan device");
        let device = unsafe { Box::from_raw(device) };
        println!("Command test GPU: {}", device.device.adapter_info().name);
        device
    }

    fn buffer(device: &NativeDevice, size: u64, usage: wgpu::BufferUsages) -> Box<NativeBuffer> {
        let buffer = unsafe { wpe_webgpu_buffer_create(device, size, usage.bits(), false) };
        assert!(!buffer.is_null());
        unsafe { Box::from_raw(buffer) }
    }

    fn texture(device: &NativeDevice, format: u32) -> Box<NativeTexture> {
        let descriptor = NativeTextureDescriptor {
            width: WIDTH,
            height: HEIGHT,
            depth_or_array_layers: 1,
            mip_level_count: 1,
            sample_count: 1,
            dimension: 2,
            format,
            usage: (wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::COPY_SRC
                | wgpu::TextureUsages::COPY_DST)
                .bits(),
        };
        let texture = unsafe { wpe_webgpu_texture_create(device, &descriptor) };
        assert!(!texture.is_null());
        unsafe { Box::from_raw(texture) }
    }

    fn view(texture: &NativeTexture) -> Box<NativeTextureView> {
        let view = unsafe { wpe_webgpu_texture_create_view(texture) };
        assert!(!view.is_null());
        unsafe { Box::from_raw(view) }
    }

    fn encoder(device: &NativeDevice) -> Box<NativeCommandEncoder> {
        let encoder = unsafe { wpe_webgpu_command_encoder_create(device) };
        assert!(!encoder.is_null());
        unsafe { Box::from_raw(encoder) }
    }

    fn finish(encoder: &mut NativeCommandEncoder) -> Box<NativeCommandBuffer> {
        let buffer = unsafe { wpe_webgpu_command_encoder_finish(encoder) };
        assert!(!buffer.is_null());
        assert!(unsafe { wpe_webgpu_command_encoder_finish(encoder) }.is_null());
        unsafe { Box::from_raw(buffer) }
    }

    fn submit(device: &NativeDevice, buffers: &[*mut NativeCommandBuffer]) -> bool {
        unsafe { wpe_webgpu_queue_submit(device, buffers.as_ptr(), buffers.len()) }
    }

    fn clear(encoder: &mut NativeCommandEncoder, view: &NativeTextureView, color: [u8; 4]) -> bool {
        let [r, g, b, a] = color.map(|channel| f64::from(channel) / 255.0);
        unsafe { wpe_webgpu_command_encoder_clear_color(encoder, view, r, g, b, a) }
    }

    fn readback(buffer: &mut NativeBuffer, size: u64) -> Vec<u8> {
        let mut result = vec![0; size as usize];
        unsafe {
            assert!(wpe_webgpu_buffer_map(buffer, 1, 0, size));
            assert!(wpe_webgpu_buffer_read_mapped(
                buffer,
                0,
                result.as_mut_ptr(),
                result.len()
            ));
            wpe_webgpu_buffer_unmap(buffer);
        }
        result
    }

    fn record_clear(
        device: &NativeDevice,
        texture: &NativeTexture,
        color: [u8; 4],
    ) -> Box<NativeCommandBuffer> {
        let view = view(texture);
        let mut encoder = encoder(device);
        assert!(clear(&mut encoder, &view, color));
        let command = finish(&mut encoder);
        assert!(!clear(&mut encoder, &view, color));
        unsafe { wpe_webgpu_command_encoder_release(Box::into_raw(encoder)) };
        command
    }

    fn record_image_readback(
        device: &NativeDevice,
        image: &NativeTexture,
        destination: &NativeBuffer,
    ) -> Box<NativeCommandBuffer> {
        let intermediate = buffer(device, IMAGE_BYTES, COPY_BOTH);
        let mut encoder = encoder(device);
        unsafe {
            assert!(wpe_webgpu_command_encoder_copy_texture_to_buffer(
                &mut *encoder,
                image,
                &*intermediate,
                0,
                0,
                WIDTH,
                HEIGHT,
                0,
                STRIDE,
            ));
            assert!(wpe_webgpu_command_encoder_copy_buffer_to_buffer(
                &mut *encoder,
                &*intermediate,
                0,
                destination,
                0,
                IMAGE_BYTES,
            ));
            // Also copy a tight single pixel at the nonzero image origin to an offset.
            assert!(wpe_webgpu_command_encoder_copy_texture_to_buffer(
                &mut *encoder,
                image,
                destination,
                1,
                1,
                1,
                1,
                IMAGE_BYTES,
                0,
            ));
            wpe_webgpu_buffer_release(Box::into_raw(intermediate));
        }
        finish(&mut encoder)
    }

    fn assert_pixels(buffer: &mut NativeBuffer, expected: [u8; 4]) {
        let data = readback(buffer, IMAGE_BYTES + 4);
        for row in 0..HEIGHT as usize {
            let start = row * STRIDE as usize;
            let row = &data[start..start + WIDTH as usize * 4];
            for pixel in row.chunks_exact(4) {
                assert_eq!(pixel, expected);
            }
        }
        assert_eq!(&data[IMAGE_BYTES as usize..], expected);
    }

    #[test]
    fn real_clear_and_image_copy_across_two_submissions_both_formats() {
        let device = hardware_device();
        let rgba = texture(&device, RGBA8);
        let bgra = texture(&device, BGRA8);
        let rgba_readback = &mut *buffer(&device, IMAGE_BYTES + 4, READBACK);
        let bgra_readback = &mut *buffer(&device, IMAGE_BYTES + 4, READBACK);
        let mut first = record_clear(&device, &rgba, COLOR_A);
        let mut second = record_clear(&device, &bgra, COLOR_B);
        assert!(submit(&device, &mut [&mut *first, &mut *second]));
        assert!(!submit(&device, &mut [&mut *first]));
        let mut rgba_copy = record_image_readback(&device, &rgba, rgba_readback);
        let mut bgra_copy = record_image_readback(&device, &bgra, bgra_readback);
        assert!(submit(&device, &mut [&mut *rgba_copy, &mut *bgra_copy]));
        assert_pixels(rgba_readback, COLOR_A);
        let [r, g, b, a] = COLOR_B;
        assert_pixels(bgra_readback, [b, g, r, a]);
        unsafe {
            wpe_webgpu_command_buffer_release(Box::into_raw(first));
            wpe_webgpu_command_buffer_release(Box::into_raw(second));
            wpe_webgpu_command_buffer_release(Box::into_raw(rgba_copy));
            wpe_webgpu_command_buffer_release(Box::into_raw(bgra_copy));
        }
    }

    #[test]
    fn tight_off_origin_copy_reads_selected_pixel_not_origin() {
        let device = hardware_device();
        let texture = texture(&device, RGBA8);
        let image = texture
            .for_device(&device.identity, wgpu::TextureUsages::COPY_DST)
            .unwrap();
        let texels = [COLOR_A, COLOR_A, COLOR_A, COLOR_A, COLOR_B, COLOR_A];
        let bytes = texels.concat();
        device.queue.write_texture(
            image.as_image_copy(),
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(WIDTH * 4),
                rows_per_image: None,
            },
            image.size(),
        );
        let mut destination = buffer(&device, 8, READBACK);
        let mut encoder = encoder(&device);
        unsafe {
            assert!(wpe_webgpu_command_encoder_copy_texture_to_buffer(
                &mut *encoder,
                &*texture,
                &*destination,
                0,
                0,
                1,
                1,
                0,
                0
            ));
            assert!(wpe_webgpu_command_encoder_copy_texture_to_buffer(
                &mut *encoder,
                &*texture,
                &*destination,
                1,
                1,
                1,
                1,
                4,
                0
            ));
        }
        let mut command = finish(&mut encoder);
        assert!(submit(&device, &[&mut *command]));
        assert_eq!(readback(&mut destination, 8), [COLOR_A, COLOR_B].concat());
    }

    fn record_copy(
        device: &NativeDevice,
        source: &NativeBuffer,
        dest: &NativeBuffer,
    ) -> Box<NativeCommandBuffer> {
        let mut encoder = encoder(device);
        assert!(unsafe {
            wpe_webgpu_command_encoder_copy_buffer_to_buffer(&mut *encoder, source, 0, dest, 0, 4)
        });
        finish(&mut encoder)
    }

    fn write_bytes(device: &NativeDevice, target: &mut NativeBuffer, bytes: [u8; 4]) {
        assert!(unsafe { wpe_webgpu_buffer_write(device, target, 0, bytes.as_ptr(), bytes.len()) });
    }

    #[test]
    fn list_validation_does_not_consume_or_execute_earlier_entries() {
        let device = hardware_device();
        let other = hardware_device();
        let mut source = buffer(&device, 4, COPY_BOTH);
        write_bytes(&device, &mut source, COLOR_A);
        let mut dest = buffer(&device, 4, READBACK);
        let mut valid = record_copy(&device, &source, &dest);
        let mut foreign = finish(&mut encoder(&other));
        let valid_ptr = &mut *valid as *mut _;
        for list in [
            [valid_ptr, ptr::null_mut()],
            [valid_ptr, valid_ptr],
            [valid_ptr, &mut *foreign],
        ] {
            assert!(!submit(&device, &list));
            assert_eq!(readback(&mut dest, 4), [0; 4]);
        }
        assert!(submit(&device, &[valid_ptr]));
        assert_eq!(readback(&mut dest, 4), COLOR_A);
        let mut unconsumed = finish(&mut encoder(&device));
        assert!(!submit(&device, &[&mut *unconsumed, valid_ptr]));
        assert!(submit(&device, &[&mut *unconsumed]));
        assert!(submit(&other, &[&mut *foreign]));
    }

    #[test]
    fn destroyed_resource_after_finish_rejects_whole_native_submission() {
        let device = hardware_device();
        let mut source = buffer(&device, 4, COPY_BOTH);
        write_bytes(&device, &mut source, COLOR_A);
        let mut dest = buffer(&device, 4, READBACK);
        let mut valid = record_copy(&device, &source, &dest);
        let mut doomed_texture = texture(&device, RGBA8);
        let mut invalid = record_clear(&device, &doomed_texture, COLOR_B);
        unsafe { wpe_webgpu_texture_destroy(&mut *doomed_texture) };
        assert!(!submit(&device, &[&mut *valid, &mut *invalid]));
        assert_eq!(readback(&mut dest, 4), [0; 4]);
        assert!(!submit(&device, &[&mut *valid]));
        let mut retry = record_copy(&device, &source, &dest);
        assert!(submit(&device, &[&mut *retry]));
        assert_eq!(readback(&mut dest, 4), COLOR_A);
    }

    #[test]
    fn foreign_device_cannot_write_or_clear_resources() {
        let owner = hardware_device();
        let foreign = hardware_device();
        let mut dest = buffer(&owner, IMAGE_BYTES + 4, READBACK);
        write_bytes(&owner, &mut dest, COLOR_A);
        assert!(!unsafe {
            wpe_webgpu_buffer_write(&*foreign, &mut *dest, 0, COLOR_B.as_ptr(), COLOR_B.len())
        });
        assert_eq!(readback(&mut dest, 4), COLOR_A);

        let image = texture(&owner, RGBA8);
        let mut clear_command = record_clear(&owner, &image, COLOR_A);
        assert!(submit(&owner, &[&mut *clear_command]));
        let view = view(&image);
        let mut foreign_encoder = encoder(&foreign);
        assert!(!clear(&mut foreign_encoder, &view, COLOR_B));
        let mut rejected_clear = finish(&mut foreign_encoder);
        assert!(submit(&foreign, &[&mut *rejected_clear]));
        let mut copy = record_image_readback(&owner, &image, &dest);
        assert!(submit(&owner, &[&mut *copy]));
        assert_pixels(&mut dest, COLOR_A);
    }

    #[test]
    fn explicit_device_destroy_invalidates_surviving_handles() {
        let mut device = hardware_device();
        let mut dest = buffer(&device, 4, READBACK);
        let image = texture(&device, RGBA8);
        let image_view = view(&image);
        let mut unfinished = encoder(&device);
        let mut finished = record_clear(&device, &image, COLOR_A);
        unsafe {
            assert!(wpe_webgpu_buffer_map(&mut *dest, 1, 0, 4));
            crate::wpe_webgpu_device_mark_destroyed(&mut *device);
            assert!(wpe_webgpu_command_encoder_create(&*device).is_null());
            assert!(wpe_webgpu_texture_create_view(&*image).is_null());
            assert!(!clear(&mut unfinished, &image_view, COLOR_B));
            assert!(wpe_webgpu_command_encoder_finish(&mut *unfinished).is_null());
            assert!(!submit(&device, &[&mut *finished]));
            assert!(!submit(&device, &[]));
            let mut output = [0_u8; 4];
            assert!(!wpe_webgpu_buffer_read_mapped(
                &mut *dest,
                0,
                output.as_mut_ptr(),
                output.len()
            ));
            wpe_webgpu_buffer_unmap(&mut *dest);
            assert!(!wpe_webgpu_buffer_map(&mut *dest, 1, 0, 4));
        }
    }

    #[test]
    fn encode_rejects_bad_devices_resources_ranges_and_layouts() {
        let device = hardware_device();
        let other = hardware_device();
        let mut encoder = encoder(&device);
        let encoder_ptr = &mut *encoder as *mut _;
        let mut source = buffer(&device, 4, COPY_BOTH);
        let dest = buffer(&device, IMAGE_BYTES + 4, READBACK);
        let foreign = buffer(&other, 4, COPY_BOTH);
        let mut image = texture(&device, RGBA8);
        let image_view = view(&image);
        let foreign_image = texture(&other, RGBA8);
        let foreign_view = view(&foreign_image);
        unsafe {
            assert!(!wpe_webgpu_command_encoder_copy_buffer_to_buffer(
                encoder_ptr,
                &*foreign,
                0,
                &*dest,
                0,
                4
            ));
            assert!(!wpe_webgpu_command_encoder_copy_buffer_to_buffer(
                encoder_ptr,
                &*source,
                0,
                &*source,
                0,
                4
            ));
            assert!(!wpe_webgpu_command_encoder_copy_buffer_to_buffer(
                encoder_ptr,
                &*source,
                2,
                &*dest,
                0,
                4
            ));
            assert!(!wpe_webgpu_command_encoder_copy_buffer_to_buffer(
                encoder_ptr,
                &*source,
                0,
                &*dest,
                0,
                8
            ));
            wpe_webgpu_buffer_destroy(&mut *source);
            assert!(!wpe_webgpu_command_encoder_copy_buffer_to_buffer(
                encoder_ptr,
                &*source,
                0,
                &*dest,
                0,
                4
            ));
            assert!(!wpe_webgpu_command_encoder_clear_color(
                encoder_ptr,
                &*foreign_view,
                0.,
                0.,
                0.,
                1.
            ));
            assert!(!wpe_webgpu_command_encoder_clear_color(
                encoder_ptr,
                &*image_view,
                f64::NAN,
                0.,
                0.,
                1.
            ));
            for (x, y, w, h, offset, stride) in [
                (WIDTH, 0, 1, 1, 0, 0),
                (u32::MAX, 0, 2, 1, 0, 0),
                (0, 0, WIDTH, HEIGHT, 0, 0),
                (0, 0, WIDTH, HEIGHT, 0, WIDTH * 4),
                (0, 0, 1, 1, 2, 0),
                (0, 0, 1, 1, IMAGE_BYTES + 4, 0),
                (0, 0, 0, 1, 0, 0),
            ] {
                assert!(!wpe_webgpu_command_encoder_copy_texture_to_buffer(
                    encoder_ptr,
                    &*image,
                    &*dest,
                    x,
                    y,
                    w,
                    h,
                    offset,
                    stride
                ));
            }
            wpe_webgpu_texture_destroy(&mut *image);
            assert!(!wpe_webgpu_command_encoder_clear_color(
                encoder_ptr,
                &*image_view,
                0.,
                0.,
                0.,
                1.
            ));
            assert!(!wpe_webgpu_command_encoder_copy_texture_to_buffer(
                encoder_ptr,
                &*image,
                &*dest,
                0,
                0,
                1,
                1,
                0,
                0
            ));
        }
        let mut empty = finish(&mut encoder);
        assert!(submit(&device, &[&mut *empty]));
    }
}
