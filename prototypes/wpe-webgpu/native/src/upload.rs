use super::NativeDevice;
use super::texture::NativeTexture;
use std::panic::{AssertUnwindSafe, catch_unwind};

fn write_texture(
    device: &NativeDevice,
    texture: &wgpu::Texture,
    origin: wgpu::Origin3d,
    extent: wgpu::Extent3d,
    data: &[u8],
    layout: wgpu::TexelCopyBufferLayout,
) -> bool {
    let internal = device.device.push_error_scope(wgpu::ErrorFilter::Internal);
    let allocation = device
        .device
        .push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let validation = device
        .device
        .push_error_scope(wgpu::ErrorFilter::Validation);
    let destination = wgpu::TexelCopyTextureInfo {
        texture,
        mip_level: 0,
        origin,
        aspect: wgpu::TextureAspect::All,
    };
    // Queue writes allow unaligned source offsets and row pitches. wgpu checks
    // region and layout bounds, and copies the caller's bytes during this call.
    device
        .queue
        .write_texture(destination, data, layout, extent);
    let mut succeeded = true;
    for error in [validation.pop(), allocation.pop(), internal.pop()] {
        if let Some(error) = pollster::block_on(error) {
            eprintln!("WPE WebGPU writeTexture: {error}");
            succeeded = false;
        }
    }
    succeeded
}

unsafe fn source_bytes<'a>(data: *const u8, size: usize) -> Option<&'a [u8]> {
    if size == 0 {
        return Some(&[]);
    }
    if data.is_null() || size > isize::MAX as usize {
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts(data, size) })
}

/// # Safety
/// Non-null device and texture handles must be live. A nonempty data range
/// must be readable for the duration of this call. Serialize related operations.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_queue_write_texture(
    device: *const NativeDevice,
    texture: *const NativeTexture,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    data: *const u8,
    data_size: usize,
    offset: u64,
    bytes_per_row: u32,
) -> bool {
    let operation = || {
        let device = unsafe { device.as_ref() }?;
        let texture = unsafe { texture.as_ref() }?;
        let texture = texture.for_device(&device.identity, wgpu::TextureUsages::COPY_DST)?;
        let data = unsafe { source_bytes(data, data_size) }?;
        let origin = wgpu::Origin3d { x, y, z: 0 };
        let extent = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let layout = wgpu::TexelCopyBufferLayout {
            offset,
            bytes_per_row: (bytes_per_row != 0).then_some(bytes_per_row),
            rows_per_image: None,
        };
        Some(write_texture(device, texture, origin, extent, data, layout))
    };
    match catch_unwind(AssertUnwindSafe(operation)) {
        Ok(result) => result.unwrap_or(false),
        Err(payload) => {
            eprintln!("WPE WebGPU writeTexture: native operation panicked");
            std::mem::forget(payload);
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::texture::{
        FORMAT_BGRA8_UNORM, FORMAT_RGBA8_UNORM, FORMAT_RGBA8_UNORM_SRGB, FORMAT_RGBA16_FLOAT,
        NativeTextureDescriptor, wpe_webgpu_texture_create, wpe_webgpu_texture_destroy,
    };
    use crate::{POWER_HIGH, discover_hardware_adapter};
    use std::sync::mpsc;
    use std::time::Duration;

    const WIDTH: u32 = 3;
    const HEIGHT: u32 = 3;
    const ROW_STRIDE: u32 = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    const COPY_USAGE: wgpu::TextureUsages =
        wgpu::TextureUsages::COPY_SRC.union(wgpu::TextureUsages::COPY_DST);
    const BASE_PIXEL: [u8; 4] = [1, 2, 3, 4];

    fn texture(
        device: &NativeDevice,
        format: u32,
        usage: wgpu::TextureUsages,
    ) -> Box<NativeTexture> {
        let descriptor = NativeTextureDescriptor {
            width: WIDTH,
            height: HEIGHT,
            depth_or_array_layers: 1,
            mip_level_count: 1,
            sample_count: 1,
            dimension: 2,
            format,
            usage: usage.bits(),
        };
        let texture = unsafe { wpe_webgpu_texture_create(device, &descriptor) };
        assert!(!texture.is_null());
        unsafe { Box::from_raw(texture) }
    }

    fn upload(
        device: &NativeDevice,
        texture: &NativeTexture,
        region: [u32; 4],
        data: &[u8],
        offset: u64,
        pitch: u32,
    ) -> bool {
        let [x, y, width, height] = region;
        unsafe {
            wpe_webgpu_queue_write_texture(
                device,
                texture,
                x,
                y,
                width,
                height,
                data.as_ptr(),
                data.len(),
                offset,
                pitch,
            )
        }
    }

    fn copy_to_readback(device: &NativeDevice, texture: &NativeTexture) -> wgpu::Buffer {
        let texture = texture
            .for_device(&device.identity, wgpu::TextureUsages::COPY_SRC)
            .unwrap();
        let buffer = device.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(HEIGHT * ROW_STRIDE),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(ROW_STRIDE),
                    rows_per_image: None,
                },
            },
            texture.size(),
        );
        device.queue.submit([encoder.finish()]);
        buffer
    }

    fn read_pixels(device: &NativeDevice, texture: &NativeTexture) -> Vec<u8> {
        let format = texture
            .for_device(&device.identity, wgpu::TextureUsages::COPY_SRC)
            .unwrap()
            .format();
        let bytes_per_texel = format.block_copy_size(None).unwrap();
        let row_bytes = (WIDTH * bytes_per_texel) as usize;
        let buffer = copy_to_readback(device, texture);
        let (sender, receiver) = mpsc::channel();
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                sender.send(result).unwrap();
            });
        assert!(device.wait_idle(Duration::from_secs(5)));
        receiver.try_recv().unwrap().unwrap();
        let data = buffer.slice(..).get_mapped_range().unwrap();
        let pixels = data
            .chunks_exact(ROW_STRIDE as usize)
            .flat_map(|row| &row[..row_bytes])
            .copied()
            .collect();
        drop(data);
        buffer.unmap();
        pixels
    }

    fn reject_invalid_uploads(device: &NativeDevice, target: &NativeTexture) {
        let source = [99; 32];
        assert!(!upload(device, target, [0, 0, 2, 2], &source, 0, 0));
        assert!(!upload(device, target, [0, 0, 2, 2], &source, 0, 7));
        assert!(!upload(device, target, [0, 0, 2, 2], &source[..15], 0, 8));
        assert!(!upload(device, target, [0, 0, 1, 1], &source, u64::MAX, 0));
        assert!(!upload(device, target, [2, 2, 2, 2], &source, 0, 8));
        assert!(!upload(device, target, [0, 0, 1, 1], &[], 0, 0));
        assert!(!unsafe {
            wpe_webgpu_queue_write_texture(device, target, 0, 0, 1, 1, std::ptr::null(), 4, 0, 0)
        });
    }

    #[test]
    fn separate_native_instance_cannot_upload_to_foreign_texture() {
        let first_adapter =
            discover_hardware_adapter(POWER_HIGH).expect("physical Vulkan adapter unavailable");
        let second_adapter =
            discover_hardware_adapter(POWER_HIGH).expect("physical Vulkan adapter unavailable");
        let owner = NativeDevice::request(&first_adapter).expect("could not request Vulkan device");
        let foreign =
            NativeDevice::request(&second_adapter).expect("could not request Vulkan device");
        let target = texture(&owner, FORMAT_RGBA8_UNORM, COPY_USAGE);
        let initial = BASE_PIXEL.repeat((WIDTH * HEIGHT) as usize);
        assert!(upload(
            &owner,
            &target,
            [0, 0, WIDTH, HEIGHT],
            &initial,
            0,
            WIDTH * 4
        ));
        assert!(!upload(
            &foreign,
            &target,
            [0, 0, 1, 1],
            &[50, 60, 70, 80],
            0,
            0
        ));
        assert_eq!(read_pixels(&owner, &target), initial);
    }

    #[test]
    fn private_float16_upload_preserves_full_texels_and_padded_rows() {
        let adapter =
            discover_hardware_adapter(POWER_HIGH).expect("physical Vulkan adapter unavailable");
        let device = NativeDevice::request(&adapter).expect("could not request Vulkan device");
        let target = texture(&device, FORMAT_RGBA16_FLOAT, COPY_USAGE);
        // IEEE 754 binary16 little-endian, including negative and >1 values.
        let base = [0, 0x3c, 0, 0x38, 0, 0xbc, 0, 0x40];
        let first = [0, 0x34, 0, 0x40, 0, 0xc0, 0, 0x3c];
        let second = [0, 0x30, 0, 0x44, 0, 0xb4, 0, 0x38];
        let initial = base.repeat((WIDTH * HEIGHT) as usize);
        assert!(upload(
            &device,
            &target,
            [0, 0, WIDTH, HEIGHT],
            &initial,
            0,
            WIDTH * 8
        ));
        let mut padded_rows = [0xff; 38];
        padded_rows[3..11].copy_from_slice(&first);
        padded_rows[11..19].copy_from_slice(&second);
        padded_rows[22..30].copy_from_slice(&second);
        padded_rows[30..38].copy_from_slice(&first);
        assert!(upload(&device, &target, [1, 0, 2, 2], &padded_rows, 3, 19));
        assert!(!upload(&device, &target, [1, 0, 2, 2], &padded_rows, 3, 15));
        assert!(!upload(
            &device,
            &target,
            [1, 0, 2, 2],
            &padded_rows[..37],
            3,
            19
        ));
        assert!(!upload(&device, &target, [0, 0, 1, 1], &first[..7], 0, 0));
        assert!(upload(&device, &target, [0, 2, 1, 1], &second, 0, 0));
        let expected = [base, first, second, base, second, first, second, base, base].concat();
        assert_eq!(read_pixels(&device, &target), expected);
    }

    #[test]
    fn partial_unaligned_upload_and_tight_row_read_back_exact_pixels() {
        let adapter =
            discover_hardware_adapter(POWER_HIGH).expect("physical Vulkan adapter unavailable");
        let device = NativeDevice::request(&adapter).expect("could not request Vulkan device");
        let initial = BASE_PIXEL.repeat((WIDTH * HEIGHT) as usize);
        let padded_rows = [
            99, 99, 99, 5, 6, 7, 8, 9, 10, 11, 12, 99, 99, 99, 13, 14, 15, 16, 17, 18, 19, 20,
        ];
        let tight_row = [21, 22, 23, 24, 25, 26, 27, 28];
        let expected = [
            BASE_PIXEL,
            [5, 6, 7, 8],
            [9, 10, 11, 12],
            BASE_PIXEL,
            [13, 14, 15, 16],
            [17, 18, 19, 20],
            [21, 22, 23, 24],
            [25, 26, 27, 28],
            BASE_PIXEL,
        ]
        .concat();
        for format in [
            FORMAT_RGBA8_UNORM,
            FORMAT_BGRA8_UNORM,
            FORMAT_RGBA8_UNORM_SRGB,
        ] {
            let mut target = texture(&device, format, COPY_USAGE);
            assert!(upload(
                &device,
                &target,
                [0, 0, WIDTH, HEIGHT],
                &initial,
                0,
                WIDTH * 4
            ));
            let mut mutable_source = padded_rows;
            assert!(upload(
                &device,
                &target,
                [1, 0, 2, 2],
                &mutable_source,
                3,
                11
            ));
            // The native ABI promises the source can be reused immediately.
            mutable_source.fill(255);
            assert!(upload(&device, &target, [0, 2, 2, 1], &tight_row, 0, 0));
            reject_invalid_uploads(&device, &target);
            assert_eq!(read_pixels(&device, &target), expected);
            unsafe { wpe_webgpu_texture_destroy(&mut *target) };
            assert!(!upload(&device, &target, [0, 0, 2, 1], &tight_row, 0, 0));
        }
        let wrong_usage = texture(&device, FORMAT_RGBA8_UNORM, wgpu::TextureUsages::COPY_SRC);
        assert!(!upload(
            &device,
            &wrong_usage,
            [0, 0, 2, 1],
            &tight_row,
            0,
            0
        ));
    }
}
