use super::dmabuf::{
    Frame, FrameMetadata, PresentState, ReleaseFailure, release_to_foreign, transition_for_export,
};
use super::{DeviceIdentity, NativeDevice};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

const DIMENSION_2D: u32 = 2;
pub(crate) const FORMAT_RGBA8_UNORM: u32 = 1;
pub(crate) const FORMAT_BGRA8_UNORM: u32 = 2;
pub(crate) const FORMAT_RGBA8_UNORM_SRGB: u32 = 3;
pub(crate) const FORMAT_RGBA16_FLOAT: u32 = 4;
pub(crate) const FORMAT_BGRA8_UNORM_SRGB: u32 = 5;
const SUPPORTED_USAGE: wgpu::TextureUsages = wgpu::TextureUsages::COPY_SRC
    .union(wgpu::TextureUsages::COPY_DST)
    .union(wgpu::TextureUsages::TEXTURE_BINDING)
    .union(wgpu::TextureUsages::RENDER_ATTACHMENT);

pub(crate) fn color_format(value: u32) -> Option<wgpu::TextureFormat> {
    match value {
        FORMAT_RGBA8_UNORM => Some(wgpu::TextureFormat::Rgba8Unorm),
        FORMAT_BGRA8_UNORM => Some(wgpu::TextureFormat::Bgra8Unorm),
        FORMAT_RGBA8_UNORM_SRGB => Some(wgpu::TextureFormat::Rgba8UnormSrgb),
        FORMAT_RGBA16_FLOAT => Some(wgpu::TextureFormat::Rgba16Float),
        FORMAT_BGRA8_UNORM_SRGB => Some(wgpu::TextureFormat::Bgra8UnormSrgb),
        _ => None,
    }
}

/// Layout matches wpe_webgpu_texture_descriptor in the C header.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NativeTextureDescriptor {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) depth_or_array_layers: u32,
    pub(crate) mip_level_count: u32,
    pub(crate) sample_count: u32,
    pub(crate) dimension: u32,
    pub(crate) format: u32,
    pub(crate) usage: u32,
}

impl NativeTextureDescriptor {
    fn is_single_2d_image(&self) -> bool {
        let single_subresource = self.depth_or_array_layers == 1 && self.mip_level_count == 1;
        self.dimension == DIMENSION_2D && single_subresource && self.sample_count == 1
    }

    fn native_descriptor(&self, limits: &wgpu::Limits) -> Option<wgpu::TextureDescriptor<'static>> {
        if !self.is_single_2d_image() {
            return None;
        }
        let valid_dimension = |size| (1..=limits.max_texture_dimension_2d).contains(&size);
        if !valid_dimension(self.width) || !valid_dimension(self.height) {
            return None;
        }
        let format = color_format(self.format)?;
        let usage = wgpu::TextureUsages::from_bits(self.usage)?;
        if usage.is_empty() || !SUPPORTED_USAGE.contains(usage) {
            return None;
        }
        Some(wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: self.width,
                height: self.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        })
    }
}

/// Owning texture handle. Release and logical destruction are distinct.
pub struct NativeTexture {
    texture: wgpu::Texture,
    view_format: Option<wgpu::TextureFormat>,
    device: wgpu::Device,
    identity: DeviceIdentity,
    destroyed: Arc<AtomicBool>,
    present: Option<(Frame, Arc<PresentState>)>,
}

/// The view retains its texture and shares its logical destruction state.
#[derive(Clone)]
pub struct NativeTextureView {
    view: wgpu::TextureView,
    format: wgpu::TextureFormat,
    identity: DeviceIdentity,
    destroyed: Arc<AtomicBool>,
    present: Option<Arc<PresentState>>,
}

impl NativeTextureView {
    pub(crate) fn format(&self) -> wgpu::TextureFormat {
        self.format
    }

    pub(crate) fn present_state(&self) -> Option<&Arc<PresentState>> {
        self.present.as_ref()
    }

    pub(crate) fn attachment(&self, identity: &DeviceIdentity) -> Option<&wgpu::TextureView> {
        self.for_device(identity, wgpu::TextureUsages::RENDER_ATTACHMENT)
    }

    pub(crate) fn sampled_view(&self, identity: &DeviceIdentity) -> Option<&wgpu::TextureView> {
        // One-way DMA-BUF render targets never support sampling.
        if self.present.is_some() {
            return None;
        }
        self.for_device(identity, wgpu::TextureUsages::TEXTURE_BINDING)
    }

    fn for_device(
        &self,
        identity: &DeviceIdentity,
        usage: wgpu::TextureUsages,
    ) -> Option<&wgpu::TextureView> {
        if self.destroyed.load(Ordering::Relaxed) || !self.identity.same_live_device(identity) {
            return None;
        }
        self.view
            .texture()
            .usage()
            .contains(usage)
            .then_some(&self.view)
    }
}

pub(crate) fn with_error_scopes<T>(
    device: &wgpu::Device,
    operation: impl FnOnce() -> T,
) -> Option<T> {
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let allocation = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let result = operation();
    let mut succeeded = true;
    for error in [validation.pop(), allocation.pop(), internal.pop()] {
        if let Some(error) = pollster::block_on(error) {
            eprintln!("WPE WebGPU texture: {error}");
            succeeded = false;
        }
    }
    succeeded.then_some(result)
}

fn ffi<T>(default: T, operation: impl FnOnce() -> T) -> T {
    match catch_unwind(AssertUnwindSafe(operation)) {
        Ok(result) => result,
        Err(payload) => {
            eprintln!("WPE WebGPU texture: native operation panicked");
            std::mem::forget(payload);
            default
        }
    }
}

impl NativeTexture {
    fn create(device: &NativeDevice, descriptor: &NativeTextureDescriptor) -> Option<Self> {
        if !device.identity.is_live() {
            return None;
        }
        let descriptor = descriptor.native_descriptor(&device.device.limits())?;
        let texture =
            with_error_scopes(&device.device, || device.device.create_texture(&descriptor))?;
        Some(Self::from_texture(device, texture, None, None))
    }

    pub(crate) fn from_texture(
        device: &NativeDevice,
        texture: wgpu::Texture,
        frame: Option<Frame>,
        view_format: Option<wgpu::TextureFormat>,
    ) -> Self {
        let destroyed = Arc::new(AtomicBool::new(false));
        let present = frame.map(|frame| {
            let state = Arc::new(PresentState::new(Arc::clone(&destroyed)));
            (frame, state)
        });
        Self {
            texture,
            view_format,
            device: device.device.clone(),
            identity: device.identity.clone(),
            destroyed,
            present,
        }
    }

    pub(crate) fn export_after_render(&mut self, device: &NativeDevice) -> Option<FrameMetadata> {
        if !self.identity.same_live_device(&device.identity) {
            return None;
        }
        if !self.present_state()?.can_export() {
            return None;
        }
        // Irreversible once begun, even if the release or wait fails.
        self.destroyed.store(true, Ordering::Relaxed);
        let (frame, _) = self.present.take()?;
        let released = self.finish_export(device);
        released.then(|| frame.into_metadata())
    }

    fn finish_export(&self, device: &NativeDevice) -> bool {
        if ffi(None, || transition_for_export(device, &self.texture)).is_none() {
            self.texture.destroy();
            return false;
        }
        let result = ffi(Err(ReleaseFailure::CompletionUnknown), || {
            release_to_foreign(&device.device, &self.texture)
        });
        if matches!(result, Err(ReleaseFailure::CompletionUnknown)) {
            // Fail closed. Raw Vulkan work might still reference the image;
            // keep it alive rather than free it in flight.
            device.identity.mark_destroyed();
            std::mem::forget(self.texture.clone());
            return false;
        }
        self.texture.destroy();
        result.is_ok()
    }

    pub(crate) fn present_state(&self) -> Option<&Arc<PresentState>> {
        self.present.as_ref().map(|(_, state)| state)
    }

    pub(crate) fn for_device(
        &self,
        identity: &DeviceIdentity,
        usage: wgpu::TextureUsages,
    ) -> Option<&wgpu::Texture> {
        if self.destroyed.load(Ordering::Relaxed) || !self.identity.same_live_device(identity) {
            return None;
        }
        self.texture
            .usage()
            .contains(usage)
            .then_some(&self.texture)
    }

    fn create_view(&self, format: wgpu::TextureFormat) -> Option<NativeTextureView> {
        if self.destroyed.load(Ordering::Relaxed) || !self.identity.is_live() {
            return None;
        }
        if format != self.texture.format() && self.view_format != Some(format) {
            return None;
        }
        let view = with_error_scopes(&self.device, || {
            self.texture.create_view(&wgpu::TextureViewDescriptor {
                format: Some(format),
                ..Default::default()
            })
        })?;
        Some(NativeTextureView {
            view,
            format,
            identity: self.identity.clone(),
            destroyed: Arc::clone(&self.destroyed),
            present: self.present_state().cloned(),
        })
    }

    fn destroy(&mut self) {
        if !self.destroyed.swap(true, Ordering::Relaxed) && self.identity.is_live() {
            self.texture.destroy();
        }
        self.present = None;
    }
}

/// # Safety
/// Non-null pointers must refer to live device and descriptor objects for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_texture_descriptor_supported(
    device: *const NativeDevice,
    descriptor: *const NativeTextureDescriptor,
) -> bool {
    ffi(false, || {
        let (Some(device), Some(descriptor)) =
            (unsafe { device.as_ref() }, unsafe { descriptor.as_ref() })
        else {
            return false;
        };
        device.identity.is_live()
            && descriptor
                .native_descriptor(&device.device.limits())
                .is_some()
    })
}

/// # Safety
/// Non-null pointers must refer to live device and descriptor objects for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_texture_create(
    device: *const NativeDevice,
    descriptor: *const NativeTextureDescriptor,
) -> *mut NativeTexture {
    ffi(ptr::null_mut(), || {
        let Some(device) = (unsafe { device.as_ref() }) else {
            return ptr::null_mut();
        };
        let Some(descriptor) = (unsafe { descriptor.as_ref() }) else {
            return ptr::null_mut();
        };
        match NativeTexture::create(device, descriptor) {
            Some(texture) => Box::into_raw(Box::new(texture)),
            None => ptr::null_mut(),
        }
    })
}

/// # Safety
/// A non-null texture must be live for this call and not concurrently modified.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_texture_create_view(
    texture: *const NativeTexture,
) -> *mut NativeTextureView {
    ffi(ptr::null_mut(), || {
        let Some(texture) = (unsafe { texture.as_ref() }) else {
            return ptr::null_mut();
        };
        into_view_handle(texture.create_view(texture.texture.format()))
    })
}

/// # Safety
/// A non-null texture must be live for this call and not concurrently modified.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_texture_create_view_with_format(
    texture: *const NativeTexture,
    format: u32,
) -> *mut NativeTextureView {
    ffi(ptr::null_mut(), || {
        let (Some(texture), Some(format)) = (unsafe { texture.as_ref() }, color_format(format))
        else {
            return ptr::null_mut();
        };
        into_view_handle(texture.create_view(format))
    })
}

fn into_view_handle(view: Option<NativeTextureView>) -> *mut NativeTextureView {
    match view {
        Some(view) => Box::into_raw(Box::new(view)),
        None => ptr::null_mut(),
    }
}

/// # Safety
/// A non-null texture must be live and not concurrently used.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_texture_destroy(texture: *mut NativeTexture) {
    ffi((), || {
        if let Some(texture) = unsafe { texture.as_mut() } {
            texture.destroy();
        }
    });
}

unsafe fn release<T>(handle: *mut T) {
    if !handle.is_null() {
        ffi((), || drop(unsafe { Box::from_raw(handle) }));
    }
}

/// # Safety
/// A non-null texture must be a live owning handle, never released or used concurrently.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_texture_release(texture: *mut NativeTexture) {
    unsafe { release(texture) };
}

/// # Safety
/// A non-null view must be a live owning handle, never released or used concurrently.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_texture_view_release(view: *mut NativeTextureView) {
    unsafe { release(view) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{POWER_HIGH, wpe_webgpu_adapter_create, wpe_webgpu_device_create};
    use std::sync::mpsc;
    use std::time::Duration;

    const WIDTH: u32 = 3;
    const HEIGHT: u32 = 2;
    const RGBA: [u8; 4] = [19, 83, 147, 211];
    const BGRA: [u8; 4] = [147, 83, 19, 211];
    const ROW_STRIDE: u32 = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    const DEFAULT_DESCRIPTOR: NativeTextureDescriptor = NativeTextureDescriptor {
        width: WIDTH,
        height: HEIGHT,
        depth_or_array_layers: 1,
        mip_level_count: 1,
        sample_count: 1,
        dimension: DIMENSION_2D,
        format: FORMAT_RGBA8_UNORM,
        usage: SUPPORTED_USAGE.bits(),
    };

    fn hardware_device() -> Box<NativeDevice> {
        let adapter = wpe_webgpu_adapter_create(POWER_HIGH, false);
        assert!(!adapter.is_null(), "physical Vulkan adapter unavailable");
        let adapter = unsafe { Box::from_raw(adapter) };
        let device = unsafe { wpe_webgpu_device_create(&*adapter) };
        assert!(!device.is_null(), "could not request Vulkan device");
        let device = unsafe { Box::from_raw(device) };
        println!("Texture test GPU: {}", device.device.adapter_info().name);
        device
    }

    fn create_texture(device: &NativeDevice, format: u32) -> Box<NativeTexture> {
        let descriptor = NativeTextureDescriptor {
            format,
            ..DEFAULT_DESCRIPTOR
        };
        let texture = unsafe { wpe_webgpu_texture_create(device, &descriptor) };
        assert!(!texture.is_null());
        unsafe { Box::from_raw(texture) }
    }

    fn create_view(texture: &NativeTexture) -> Box<NativeTextureView> {
        let view = unsafe { wpe_webgpu_texture_create_view(texture) };
        assert!(!view.is_null());
        unsafe { Box::from_raw(view) }
    }

    fn encode_clear(encoder: &mut wgpu::CommandEncoder, view: &NativeTextureView) {
        let [r, g, b, a] = RGBA.map(|channel| f64::from(channel) / 255.0);
        let attachment = wgpu::RenderPassColorAttachment {
            view: &view.view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }),
                store: wgpu::StoreOp::Store,
            },
        };
        let _pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(attachment)],
            ..Default::default()
        });
    }

    fn clear_and_copy(device: &NativeDevice, view: &NativeTextureView) -> wgpu::Buffer {
        let mut encoder = device.device.create_command_encoder(&Default::default());
        encode_clear(&mut encoder, view);
        copy_and_submit(device, view, encoder)
    }

    fn copy_and_submit(
        device: &NativeDevice,
        view: &NativeTextureView,
        mut encoder: wgpu::CommandEncoder,
    ) -> wgpu::Buffer {
        let buffer = device.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: u64::from(ROW_STRIDE * HEIGHT),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.copy_texture_to_buffer(
            view.view.texture().as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(ROW_STRIDE),
                    rows_per_image: Some(HEIGHT),
                },
            },
            wgpu::Extent3d {
                width: WIDTH,
                height: HEIGHT,
                depth_or_array_layers: 1,
            },
        );
        device.queue.submit([encoder.finish()]);
        buffer
    }

    fn assert_pixels(device: &NativeDevice, buffer: &wgpu::Buffer, expected: &[u8]) {
        let (sender, receiver) = mpsc::channel();
        buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                sender.send(result).expect("map receiver missing");
            });
        assert!(device.wait_idle(Duration::from_secs(5)));
        receiver
            .try_recv()
            .expect("map callback missing")
            .expect("map failed");
        let bytes = buffer
            .slice(..)
            .get_mapped_range()
            .expect("readback unavailable");
        for row in bytes.chunks_exact(ROW_STRIDE as usize) {
            let pixels = &row[..WIDTH as usize * expected.len()];
            for pixel in pixels.chunks_exact(expected.len()) {
                assert_eq!(pixel, expected);
            }
        }
        drop(bytes);
        buffer.unmap();
    }

    #[test]
    fn default_views_render_and_read_back_both_linear_formats() {
        let device = hardware_device();
        for (format, expected) in [(FORMAT_RGBA8_UNORM, RGBA), (FORMAT_BGRA8_UNORM, BGRA)] {
            let texture = create_texture(&device, format);
            let view = create_view(&texture);
            // Release does not destroy a texture retained by a native view.
            unsafe { wpe_webgpu_texture_release(Box::into_raw(texture)) };
            assert!(view.attachment(&device.identity).is_some());
            let buffer = clear_and_copy(&device, &view);
            assert_pixels(&device, &buffer, &expected);
            unsafe { wpe_webgpu_texture_view_release(Box::into_raw(view)) };
        }
    }

    const DRAW_SHADER: &str = "
        @vertex fn vs(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
            let vertices = array(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
            return vec4(vertices[index], 0.0, 1.0);
        }
        @fragment fn fs() -> @location(0) vec4<f32> {
            return vec4(0.25, 0.5, 2.0, 0.25);
        }
    ";

    fn submit_draw(device: &NativeDevice, view: &NativeTextureView, format: u32) {
        use crate::command::*;
        use crate::shader::{wpe_webgpu_shader_module_create, wpe_webgpu_shader_module_release};
        unsafe {
            let shader =
                wpe_webgpu_shader_module_create(device, DRAW_SHADER.as_ptr(), DRAW_SHADER.len());
            assert!(!shader.is_null());
            let pipeline = wpe_webgpu_render_pipeline_create(
                device,
                shader,
                ptr::null(),
                0,
                shader,
                ptr::null(),
                0,
                format,
                ptr::null(),
            );
            assert!(!pipeline.is_null());
            wpe_webgpu_shader_module_release(shader);
            let encoder = wpe_webgpu_command_encoder_create(device);
            assert!(!encoder.is_null());
            assert!(wpe_webgpu_command_encoder_draw(
                encoder, pipeline, view, 0, 3, 0.0, 0.0, 0.0, 1.0,
            ));
            let commands = wpe_webgpu_command_encoder_finish(encoder);
            assert!(!commands.is_null());
            wpe_webgpu_command_encoder_release(encoder);
            assert!(wpe_webgpu_queue_submit(device, &commands, 1));
            wpe_webgpu_command_buffer_release(commands);
            wpe_webgpu_render_pipeline_release(pipeline);
        }
    }

    #[test]
    fn private_pipeline_draws_srgb_conversion_and_unclamped_float16() {
        let device = hardware_device();
        // sRGB encodes linear RGB, clamps blue and leaves alpha linear.
        let srgb = [137, 188, 255, 64];
        // IEEE 754 binary16 little-endian: 0.25, 0.5, 2.0, 0.25.
        let float16 = [0x00, 0x34, 0x00, 0x38, 0x00, 0x40, 0x00, 0x34];
        for (format, expected) in [
            (FORMAT_RGBA8_UNORM_SRGB, srgb.as_slice()),
            (FORMAT_RGBA16_FLOAT, float16.as_slice()),
        ] {
            let texture = create_texture(&device, format);
            let view = create_view(&texture);
            submit_draw(&device, &view, format);
            let encoder = device.device.create_command_encoder(&Default::default());
            let buffer = copy_and_submit(&device, &view, encoder);
            assert_pixels(&device, &buffer, expected);
        }
    }

    #[test]
    fn rejects_unsupported_descriptors_and_null_handles() {
        let device = hardware_device();
        let max_dimension = device.device.limits().max_texture_dimension_2d;
        let largest = NativeTextureDescriptor {
            width: max_dimension,
            height: max_dimension,
            ..DEFAULT_DESCRIPTOR
        };
        assert!(unsafe { wpe_webgpu_texture_descriptor_supported(&*device, &largest) });
        assert!(unsafe { wpe_webgpu_texture_descriptor_supported(&*device, &DEFAULT_DESCRIPTOR) });
        let oversized = max_dimension + 1;
        let invalid = [
            NativeTextureDescriptor {
                width: 0,
                ..DEFAULT_DESCRIPTOR
            },
            NativeTextureDescriptor {
                height: 0,
                ..DEFAULT_DESCRIPTOR
            },
            NativeTextureDescriptor {
                width: oversized,
                ..DEFAULT_DESCRIPTOR
            },
            NativeTextureDescriptor {
                height: oversized,
                ..DEFAULT_DESCRIPTOR
            },
            NativeTextureDescriptor {
                depth_or_array_layers: 2,
                ..DEFAULT_DESCRIPTOR
            },
            NativeTextureDescriptor {
                mip_level_count: 2,
                ..DEFAULT_DESCRIPTOR
            },
            NativeTextureDescriptor {
                sample_count: 4,
                ..DEFAULT_DESCRIPTOR
            },
            NativeTextureDescriptor {
                dimension: 3,
                ..DEFAULT_DESCRIPTOR
            },
            NativeTextureDescriptor {
                format: u32::MAX,
                ..DEFAULT_DESCRIPTOR
            },
            NativeTextureDescriptor {
                usage: 0,
                ..DEFAULT_DESCRIPTOR
            },
            NativeTextureDescriptor {
                usage: wgpu::TextureUsages::STORAGE_BINDING.bits(),
                ..DEFAULT_DESCRIPTOR
            },
            NativeTextureDescriptor {
                usage: SUPPORTED_USAGE.bits() | (1 << 31),
                ..DEFAULT_DESCRIPTOR
            },
        ];
        for descriptor in invalid {
            assert!(!unsafe { wpe_webgpu_texture_descriptor_supported(&*device, &descriptor) });
            assert!(unsafe { wpe_webgpu_texture_create(&*device, &descriptor) }.is_null());
        }
        unsafe {
            assert!(!wpe_webgpu_texture_descriptor_supported(
                ptr::null(),
                &DEFAULT_DESCRIPTOR
            ));
            assert!(!wpe_webgpu_texture_descriptor_supported(
                &*device,
                ptr::null()
            ));
            assert!(wpe_webgpu_texture_create(ptr::null(), &DEFAULT_DESCRIPTOR).is_null());
            assert!(wpe_webgpu_texture_create(&*device, ptr::null()).is_null());
            assert!(wpe_webgpu_texture_create_view(ptr::null()).is_null());
            wpe_webgpu_texture_destroy(ptr::null_mut());
            wpe_webgpu_texture_release(ptr::null_mut());
            wpe_webgpu_texture_view_release(ptr::null_mut());
        }
    }

    #[test]
    fn logical_destroy_invalidates_existing_and_new_views() {
        let device = hardware_device();
        let mut texture = create_texture(&device, FORMAT_RGBA8_UNORM);
        let view = create_view(&texture);
        unsafe {
            wpe_webgpu_texture_destroy(&mut *texture);
            wpe_webgpu_texture_destroy(&mut *texture);
            assert!(wpe_webgpu_texture_create_view(&*texture).is_null());
        }
        assert!(view.attachment(&device.identity).is_none());
        assert!(
            with_error_scopes(&device.device, || {
                let mut encoder = device.device.create_command_encoder(&Default::default());
                encode_clear(&mut encoder, &view);
                device.queue.submit([encoder.finish()]);
            })
            .is_none(),
            "destroyed texture accepted as an attachment"
        );
        unsafe {
            wpe_webgpu_texture_release(Box::into_raw(texture));
            wpe_webgpu_texture_view_release(Box::into_raw(view));
        }
    }

    #[test]
    fn texture_can_create_view_after_device_handle_release() {
        let device = hardware_device();
        let texture = create_texture(&device, FORMAT_BGRA8_UNORM);
        unsafe { crate::wpe_webgpu_device_destroy(Box::into_raw(device)) };
        let view = create_view(&texture);
        unsafe {
            wpe_webgpu_texture_release(Box::into_raw(texture));
            wpe_webgpu_texture_view_release(Box::into_raw(view));
        }
    }
}
