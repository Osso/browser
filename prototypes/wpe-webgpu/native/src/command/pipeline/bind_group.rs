use super::{NativeBindGroupLayout, NativeDevice, ffi, poll_live_device, release};
use crate::DeviceIdentity;
use crate::buffer::NativeBuffer;
use crate::sampler::NativeSampler;
use crate::texture::NativeTextureView;
use std::{mem::size_of, ptr};

/// Owns the native group, which retains its layout and binding resources.
pub struct NativeBindGroup {
    group: wgpu::BindGroup,
    identity: DeviceIdentity,
}

impl NativeBindGroup {
    pub(crate) fn for_device(&self, identity: &DeviceIdentity) -> Option<&wgpu::BindGroup> {
        self.identity
            .same_live_device(identity)
            .then_some(&self.group)
    }
}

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
        let remaining = buffer.size().checked_sub(self.offset)?;
        let size = if self.has_size { self.size } else { remaining };
        if size > remaining {
            return None;
        }
        let size = wgpu::BufferSize::new(size)?;
        Some(wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer,
            offset: self.offset,
            size: Some(size),
        }))
    }

    unsafe fn resource(&self, identity: &DeviceIdentity) -> Option<wgpu::BindingResource<'_>> {
        match (
            self.buffer.is_null(),
            self.texture_view.is_null(),
            self.sampler.is_null(),
        ) {
            (false, true, true) => {
                let buffer = unsafe { self.buffer.as_ref() }?.for_device(identity)?;
                return self.buffer_binding(buffer);
            }
            (true, false, true) | (true, true, false) => {}
            _ => return None,
        }
        if self.offset != 0 || self.has_size {
            return None;
        }
        if let Some(view) = unsafe { self.texture_view.as_ref() } {
            return view
                .sampled_view(identity)
                .map(wgpu::BindingResource::TextureView);
        }
        unsafe { self.sampler.as_ref() }?
            .for_device(identity)
            .map(wgpu::BindingResource::Sampler)
    }

    unsafe fn resolve(&self, identity: &DeviceIdentity) -> Option<wgpu::BindGroupEntry<'_>> {
        Some(wgpu::BindGroupEntry {
            binding: self.binding,
            resource: unsafe { self.resource(identity) }?,
        })
    }
}

#[derive(Debug, PartialEq, Eq)]
enum GroupError {
    RejectedDescriptor,
    NativeFailure,
}

unsafe fn resolve_entries<'a>(
    device: &NativeDevice,
    entries: *const BindGroupEntry,
    count: usize,
) -> Option<Vec<wgpu::BindGroupEntry<'a>>> {
    if count > device.device.limits().max_bindings_per_bind_group as usize
        || count > isize::MAX as usize / size_of::<BindGroupEntry>()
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
    entries
        .iter()
        .map(|entry| unsafe { entry.resolve(&device.identity) })
        .collect()
}

fn create_scoped_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    entries: &[wgpu::BindGroupEntry<'_>],
) -> Result<wgpu::BindGroup, GroupError> {
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let allocation = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout,
        entries,
    });
    let mut result = Ok(group);
    for (scope, failure) in [
        (validation, GroupError::RejectedDescriptor),
        (allocation, GroupError::NativeFailure),
        (internal, GroupError::NativeFailure),
    ] {
        if let Some(error) = pollster::block_on(scope.pop()) {
            eprintln!("WPE WebGPU bind group: {error}");
            result = Err(failure);
        }
    }
    result
}

unsafe fn create_group(
    device: &NativeDevice,
    layout: *const NativeBindGroupLayout,
    entries: *const BindGroupEntry,
    count: usize,
) -> Result<NativeBindGroup, GroupError> {
    if !poll_live_device(device) {
        return Err(GroupError::NativeFailure);
    }
    let layout = unsafe { layout.as_ref() }
        .and_then(|layout| layout.for_device(&device.identity))
        .ok_or(GroupError::RejectedDescriptor)?;
    let entries =
        unsafe { resolve_entries(device, entries, count) }.ok_or(GroupError::RejectedDescriptor)?;
    let group = create_scoped_group(&device.device, layout, &entries);
    if !poll_live_device(device) {
        return Err(GroupError::NativeFailure);
    }
    Ok(NativeBindGroup {
        group: group?,
        identity: device.identity.clone(),
    })
}

/// # Safety
/// Non-null device, layout and resource handles must remain valid and borrowed
/// for the call. Entries must contain count initialized elements for an accepted
/// nonzero count. A non-null status pointer must be writable and not alias inputs.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_bind_group_create(
    device: *const NativeDevice,
    layout: *const NativeBindGroupLayout,
    entries: *const BindGroupEntry,
    count: usize,
    descriptor_rejected: *mut bool,
) -> *mut NativeBindGroup {
    let result = ffi(Err(GroupError::NativeFailure), || {
        let device = unsafe { device.as_ref() }?;
        let group = unsafe { create_group(device, layout, entries, count) };
        Some(group.map(|group| Box::into_raw(Box::new(group))))
    });
    if let Some(rejected) = unsafe { descriptor_rejected.as_mut() } {
        *rejected = matches!(result, Err(GroupError::RejectedDescriptor));
    }
    result.unwrap_or(ptr::null_mut())
}

/// # Safety
/// A non-null handle must be owned and may only be released once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_bind_group_release(group: *mut NativeBindGroup) {
    unsafe { release(group) };
}

#[cfg(test)]
mod tests {
    use super::super::layout_entries::{
        BindGroupLayoutEntry, FILTERING_SAMPLER, FLOAT_TEXTURE_2D, READ_ONLY_STORAGE_BUFFER,
        UNIFORM_BUFFER,
    };
    use super::super::{
        NativeRenderPipeline, wpe_webgpu_bind_group_layout_create,
        wpe_webgpu_render_pipeline_create, wpe_webgpu_render_pipeline_get_bind_group_layout,
    };
    use super::*;
    use crate::buffer::{
        wpe_webgpu_buffer_create, wpe_webgpu_buffer_destroy, wpe_webgpu_buffer_write,
    };
    use crate::command::{NativeCommandEncoder, wpe_webgpu_queue_submit};
    use crate::dmabuf::{
        FrameMetadata, wpe_webgpu_dmabuf_device_create, wpe_webgpu_dmabuf_texture_create,
        wpe_webgpu_dmabuf_texture_export_after_render,
    };
    use crate::sampler::{NativeSamplerDescriptor, wpe_webgpu_sampler_create};
    use crate::shader::wpe_webgpu_shader_module_create;
    use crate::texture::{
        NativeTexture, NativeTextureDescriptor, wpe_webgpu_texture_create,
        wpe_webgpu_texture_create_view, wpe_webgpu_texture_destroy,
    };
    use crate::{POWER_HIGH, discover_hardware_adapter, wpe_webgpu_device_mark_destroyed};
    use std::fs::OpenOptions;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::sync::mpsc;
    use std::time::Duration;
    use wgpu::{BufferUsages, TextureUsages};

    const EMPTY: BindGroupEntry = BindGroupEntry {
        binding: 0,
        buffer: ptr::null(),
        offset: 0,
        size: 0,
        has_size: false,
        texture_view: ptr::null(),
        sampler: ptr::null(),
    };
    const VERTEX: &str = "
        @vertex fn vs(@builtin(vertex_index) i: u32) -> @builtin(position) vec4f {
            let points = array(vec2f(-1.0, -1.0), vec2f(3.0, -1.0), vec2f(-1.0, 3.0));
            return vec4f(points[i], 0.0, 1.0);
        }
    ";

    fn hardware_device() -> NativeDevice {
        let adapter = discover_hardware_adapter(POWER_HIGH).expect("physical Vulkan GPU");
        let device = NativeDevice::request(&adapter).expect("native device");
        println!("Bind group test GPU: {}", device.device.adapter_info().name);
        device
    }

    fn owned<T>(handle: *mut T) -> Box<T> {
        assert!(!handle.is_null());
        unsafe { Box::from_raw(handle) }
    }

    fn create_layout(
        device: &NativeDevice,
        entries: &[(u32, u32, u64)],
    ) -> Box<NativeBindGroupLayout> {
        let entries: Vec<_> = entries
            .iter()
            .map(|&(binding, kind, min_binding_size)| BindGroupLayoutEntry {
                binding,
                kind,
                min_binding_size,
                visibility: 2,
                has_dynamic_offset: 0,
            })
            .collect();
        let mut rejected = true;
        let handle = unsafe {
            wpe_webgpu_bind_group_layout_create(
                device,
                entries.as_ptr(),
                entries.len(),
                &mut rejected,
            )
        };
        assert!(!rejected);
        owned(handle)
    }

    fn create_buffer(
        device: &NativeDevice,
        size: u64,
        usage: BufferUsages,
        mapped: bool,
    ) -> Box<NativeBuffer> {
        owned(unsafe { wpe_webgpu_buffer_create(device, size, usage.bits(), mapped) })
    }

    fn create_texture(device: &NativeDevice, usage: TextureUsages) -> Box<NativeTexture> {
        let descriptor = NativeTextureDescriptor {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
            mip_level_count: 1,
            sample_count: 1,
            dimension: 2,
            format: 1,
            usage: usage.bits(),
        };
        owned(unsafe { wpe_webgpu_texture_create(device, &descriptor) })
    }

    fn create_view(texture: &NativeTexture) -> Box<NativeTextureView> {
        owned(unsafe { wpe_webgpu_texture_create_view(texture) })
    }

    fn create_sampler(device: &NativeDevice, compare: u32) -> Box<NativeSampler> {
        let descriptor = NativeSamplerDescriptor {
            address_mode_u: 1,
            address_mode_v: 1,
            address_mode_w: 1,
            mag_filter: 1,
            min_filter: 1,
            mipmap_filter: 1,
            lod_min_clamp: 0.0,
            lod_max_clamp: 32.0,
            compare,
            max_anisotropy: 1,
        };
        owned(unsafe { wpe_webgpu_sampler_create(device, &descriptor) })
    }

    fn group(
        device: &NativeDevice,
        layout: &NativeBindGroupLayout,
        entries: &[BindGroupEntry],
    ) -> Box<NativeBindGroup> {
        let mut rejected = true;
        let handle = unsafe {
            wpe_webgpu_bind_group_create(
                device,
                layout,
                entries.as_ptr(),
                entries.len(),
                &mut rejected,
            )
        };
        assert!(!rejected);
        owned(handle)
    }

    fn assert_rejected(
        device: &NativeDevice,
        layout: &NativeBindGroupLayout,
        entries: &[BindGroupEntry],
    ) {
        let mut rejected = false;
        let handle = unsafe {
            wpe_webgpu_bind_group_create(
                device,
                layout,
                entries.as_ptr(),
                entries.len(),
                &mut rejected,
            )
        };
        assert!(handle.is_null() && rejected);
    }

    fn pipeline(device: &NativeDevice, fragment: &str) -> Box<NativeRenderPipeline> {
        let shader = format!("{VERTEX}\n{fragment}");
        let shader = owned(unsafe {
            wpe_webgpu_shader_module_create(device, shader.as_ptr(), shader.len())
        });
        owned(unsafe {
            wpe_webgpu_render_pipeline_create(
                device,
                &*shader,
                ptr::null(),
                0,
                &*shader,
                ptr::null(),
                0,
                1,
                ptr::null(),
            )
        })
    }

    fn derived_layout(
        device: &NativeDevice,
        pipeline: &NativeRenderPipeline,
    ) -> Box<NativeBindGroupLayout> {
        owned(unsafe { wpe_webgpu_render_pipeline_get_bind_group_layout(device, pipeline, 0) })
    }

    fn record_draw(
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &NativeRenderPipeline,
        group: &wgpu::BindGroup,
        view: &wgpu::TextureView,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            ..Default::default()
        });
        pass.set_pipeline(&pipeline.pipeline);
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
    }

    fn render_pixel(
        device: &NativeDevice,
        pipeline: &NativeRenderPipeline,
        group: &NativeBindGroup,
    ) -> [u8; 4] {
        let color = create_texture(
            device,
            TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC,
        );
        let color = color
            .for_device(&device.identity, TextureUsages::COPY_SRC)
            .unwrap();
        let view = color.create_view(&Default::default());
        let readback = create_buffer(
            device,
            4,
            BufferUsages::COPY_DST | BufferUsages::MAP_READ,
            false,
        );
        let readback = readback.for_device(&device.identity).unwrap();
        let group = group.for_device(&device.identity).unwrap();
        let mut encoder = device.device.create_command_encoder(&Default::default());
        record_draw(&mut encoder, pipeline, group, &view);
        encoder.copy_texture_to_buffer(
            color.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: None,
                    rows_per_image: None,
                },
            },
            color.size(),
        );
        device.queue.submit([encoder.finish()]);
        read_pixel(device, readback)
    }

    fn read_pixel(device: &NativeDevice, readback: &wgpu::Buffer) -> [u8; 4] {
        let (sender, receiver) = mpsc::channel();
        readback
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                sender.send(result).unwrap()
            });
        assert!(device.wait_idle(Duration::from_secs(5)));
        receiver.try_recv().unwrap().unwrap();
        let bytes = readback.slice(..).get_mapped_range().unwrap();
        let pixel = bytes[..].try_into().unwrap();
        drop(bytes);
        readback.unmap();
        pixel
    }

    #[test]
    fn destroyed_buffer_in_existing_group_fails_on_use() {
        let device = hardware_device();
        let pipeline = pipeline(
            &device,
            "
            @group(0) @binding(0) var<uniform> color: vec4f;
            @fragment fn fs() -> @location(0) vec4f { return color; }",
        );
        let layout = derived_layout(&device, &pipeline);
        let mut buffer = create_buffer(&device, 16, BufferUsages::UNIFORM, false);
        let group = group(
            &device,
            &layout,
            &[BindGroupEntry {
                buffer: &*buffer,
                ..EMPTY
            }],
        );
        let view = create_view(&create_texture(&device, TextureUsages::RENDER_ATTACHMENT));
        let view = view.attachment(&device.identity).unwrap();
        let group = group.for_device(&device.identity).unwrap();
        assert!(
            super::super::with_error_scopes(&device.device, || {
                let mut encoder = device.device.create_command_encoder(&Default::default());
                record_draw(&mut encoder, &pipeline, group, view);
                device.queue.submit([encoder.finish()]);
            })
            .is_some()
        );
        unsafe { wpe_webgpu_buffer_destroy(&mut *buffer) };
        assert!(
            super::super::with_error_scopes(&device.device, || {
                let mut encoder = device.device.create_command_encoder(&Default::default());
                record_draw(&mut encoder, &pipeline, group, view);
                device.queue.submit([encoder.finish()]);
            })
            .is_none()
        );
    }

    #[test]
    fn uniform_bind_group_changes_real_draw_pixels_after_input_handles_are_released() {
        let device = hardware_device();
        let pipeline = pipeline(
            &device,
            "
            @group(0) @binding(0) var<uniform> color: vec4f;
            @fragment fn fs() -> @location(0) vec4f { return color; }",
        );
        let layout = derived_layout(&device, &pipeline);
        let offset = u64::from(device.device.limits().min_uniform_buffer_offset_alignment);
        let usage = BufferUsages::UNIFORM | BufferUsages::COPY_DST;
        for (color, pixel, has_size) in [
            ([1.0_f32, 0.0, 0.0, 1.0], [255, 0, 0, 255], true),
            ([0.0_f32, 1.0, 0.0, 1.0], [0, 255, 0, 255], false),
        ] {
            let mut buffer = create_buffer(&device, offset + 16, usage, false);
            let data: Vec<_> = color.into_iter().flat_map(f32::to_ne_bytes).collect();
            assert!(unsafe {
                wpe_webgpu_buffer_write(&device, &mut *buffer, offset, data.as_ptr(), data.len())
            });
            let group = group(
                &device,
                &layout,
                &[BindGroupEntry {
                    buffer: &*buffer,
                    offset,
                    size: 16,
                    has_size,
                    ..EMPTY
                }],
            );
            drop(buffer);
            assert_eq!(render_pixel(&device, &pipeline, &group), pixel);
            unsafe { wpe_webgpu_bind_group_release(Box::into_raw(group)) };
        }
    }

    #[test]
    fn sampled_bind_group_retains_texture_view_and_sampler_and_changes_draw_pixels() {
        let device = hardware_device();
        let pipeline = pipeline(&device, "
            @group(0) @binding(0) var image: texture_2d<f32>;
            @group(0) @binding(1) var image_sampler: sampler;
            @fragment fn fs() -> @location(0) vec4f { return textureSample(image, image_sampler, vec2f(0.5)); }");
        let layout = derived_layout(&device, &pipeline);
        let pixels = [33, 157, 201, 255];
        let texture = create_texture(
            &device,
            TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST,
        );
        let image = texture
            .for_device(&device.identity, TextureUsages::COPY_DST)
            .unwrap();
        device.queue.write_texture(
            image.as_image_copy(),
            &pixels,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: None,
                rows_per_image: None,
            },
            image.size(),
        );
        let view = create_view(&texture);
        let sampler = create_sampler(&device, 0);
        let group = group(
            &device,
            &layout,
            &[
                BindGroupEntry {
                    texture_view: &*view,
                    ..EMPTY
                },
                BindGroupEntry {
                    binding: 1,
                    sampler: &*sampler,
                    ..EMPTY
                },
            ],
        );
        drop((layout, texture, view, sampler));
        assert_eq!(render_pixel(&device, &pipeline, &group), pixels);
    }

    #[test]
    fn rejects_invalid_buffer_ranges_resources_layouts_and_counts() {
        let mut device = hardware_device();
        let foreign = hardware_device();
        let layout = create_layout(&device, &[(0, UNIFORM_BUFFER, 16)]);
        let storage_layout = create_layout(&device, &[(0, READ_ONLY_STORAGE_BUFFER, 16)]);
        let mut buffer = create_buffer(&device, 256, BufferUsages::UNIFORM, false);
        let storage = create_buffer(&device, 16, BufferUsages::STORAGE, false);
        let mapped = create_buffer(&device, 256, BufferUsages::UNIFORM, true);
        let foreign_buffer = create_buffer(&foreign, 256, BufferUsages::UNIFORM, false);
        let foreign_layout = create_layout(&foreign, &[(0, UNIFORM_BUFFER, 16)]);
        let valid = BindGroupEntry {
            buffer: &*buffer,
            has_size: true,
            size: 16,
            ..EMPTY
        };
        let good_group = group(&device, &layout, &[valid]);
        assert!(good_group.for_device(&foreign.identity).is_none());
        let storage_entry = BindGroupEntry {
            buffer: &*storage,
            ..EMPTY
        };
        assert!(
            group(&device, &storage_layout, &[storage_entry])
                .for_device(&device.identity)
                .is_some()
        );
        for entry in [
            EMPTY,
            BindGroupEntry {
                buffer: &*mapped,
                ..valid
            },
            BindGroupEntry {
                buffer: &*foreign_buffer,
                ..valid
            },
            BindGroupEntry {
                buffer: &*storage,
                ..valid
            },
            BindGroupEntry {
                offset: u64::MAX,
                ..valid
            },
            BindGroupEntry {
                size: u64::MAX,
                ..valid
            },
            BindGroupEntry { size: 0, ..valid },
            BindGroupEntry { size: 4, ..valid },
            BindGroupEntry { offset: 1, ..valid },
            BindGroupEntry {
                offset: 256,
                has_size: false,
                ..valid
            },
            BindGroupEntry {
                binding: 7,
                ..valid
            },
        ] {
            assert_rejected(&device, &layout, &[entry]);
        }
        assert_rejected(&device, &layout, &[valid, valid]);
        assert_rejected(&device, &layout, &[]);
        assert_rejected(&device, &foreign_layout, &[valid]);
        let empty_layout = create_layout(&device, &[]);
        assert!(
            group(&device, &empty_layout, &[])
                .for_device(&device.identity)
                .is_some()
        );
        let mut rejected = false;
        for (entries, count) in [(ptr::null(), 1), (&raw const valid, usize::MAX)] {
            let handle = unsafe {
                wpe_webgpu_bind_group_create(&device, &*layout, entries, count, &mut rejected)
            };
            assert!(handle.is_null() && rejected);
        }
        unsafe { wpe_webgpu_buffer_destroy(&mut *buffer) };
        assert_rejected(
            &device,
            &layout,
            &[BindGroupEntry {
                buffer: &*buffer,
                ..valid
            }],
        );
        unsafe { wpe_webgpu_device_mark_destroyed(&mut device) };
        assert!(good_group.for_device(&device.identity).is_none());
        let handle =
            unsafe { wpe_webgpu_bind_group_create(&device, &*layout, &valid, 1, &mut rejected) };
        assert!(handle.is_null() && !rejected);
    }

    fn present_device() -> Box<NativeDevice> {
        let adapter = discover_hardware_adapter(POWER_HIGH).expect("physical Vulkan GPU");
        let render_node = std::env::var_os("WPE_WEBGPU_TEST_RENDER_NODE")
            .unwrap_or_else(|| "/dev/dri/renderD128".into());
        let node = OpenOptions::new()
            .read(true)
            .write(true)
            .open(render_node)
            .unwrap();
        owned(unsafe { wpe_webgpu_dmabuf_device_create(&adapter, node.as_raw_fd()) })
    }

    fn export_after_clear(
        device: &NativeDevice,
        texture: &mut NativeTexture,
        view: &NativeTextureView,
    ) -> OwnedFd {
        let mut encoder = NativeCommandEncoder::create(device).unwrap();
        encoder.clear_color(view, [0.0, 0.0, 0.0, 1.0]).unwrap();
        let mut commands = encoder.finish().unwrap();
        assert!(unsafe { wpe_webgpu_queue_submit(device, &mut ptr::from_mut(&mut commands), 1) });
        let mut output = std::mem::MaybeUninit::<FrameMetadata>::uninit();
        assert!(unsafe {
            wpe_webgpu_dmabuf_texture_export_after_render(device, texture, output.as_mut_ptr())
        });
        unsafe { OwnedFd::from_raw_fd(output.assume_init().fd) }
    }

    #[test]
    fn rejects_shareable_dma_buf_view_before_and_after_one_way_export() {
        let device = present_device();
        let layout = create_layout(&device, &[(0, FLOAT_TEXTURE_2D, 0)]);
        let mut texture = owned(unsafe {
            wpe_webgpu_dmabuf_texture_create(
                &*device,
                16,
                16,
                TextureUsages::RENDER_ATTACHMENT.bits(),
                1,
            )
        });
        let view = create_view(&texture);
        let entries = [BindGroupEntry {
            texture_view: &*view,
            ..EMPTY
        }];
        assert_rejected(&device, &layout, &entries);
        let _fd = export_after_clear(&device, &mut texture, &view);
        assert_rejected(&device, &layout, &entries);
    }

    #[test]
    fn rejects_wrong_texture_usage_destroyed_views_foreign_resources_and_sampler_type() {
        let device = hardware_device();
        let foreign = hardware_device();
        let layout = create_layout(
            &device,
            &[(0, FLOAT_TEXTURE_2D, 0), (1, FILTERING_SAMPLER, 0)],
        );
        let mut texture = create_texture(&device, TextureUsages::TEXTURE_BINDING);
        let view = create_view(&texture);
        let foreign_view = create_view(&create_texture(&foreign, TextureUsages::TEXTURE_BINDING));
        let attachment = create_view(&create_texture(&device, TextureUsages::RENDER_ATTACHMENT));
        let sampler = create_sampler(&device, 0);
        let foreign_sampler = create_sampler(&foreign, 0);
        let comparison = create_sampler(&device, 2);
        let image_entry = BindGroupEntry {
            texture_view: &*view,
            ..EMPTY
        };
        let sampler_entry = BindGroupEntry {
            binding: 1,
            sampler: &*sampler,
            ..EMPTY
        };
        let valid = [image_entry, sampler_entry];
        assert!(
            group(&device, &layout, &valid)
                .for_device(&device.identity)
                .is_some()
        );
        for entry in [
            BindGroupEntry {
                texture_view: &*foreign_view,
                ..image_entry
            },
            BindGroupEntry {
                texture_view: &*attachment,
                ..image_entry
            },
            BindGroupEntry {
                sampler: &*sampler,
                ..image_entry
            },
            BindGroupEntry {
                offset: 16,
                ..image_entry
            },
        ] {
            assert_rejected(&device, &layout, &[entry, sampler_entry]);
        }
        for sampler in [&*comparison, &*foreign_sampler] {
            assert_rejected(
                &device,
                &layout,
                &[
                    image_entry,
                    BindGroupEntry {
                        sampler,
                        ..sampler_entry
                    },
                ],
            );
        }
        unsafe { wpe_webgpu_texture_destroy(&mut *texture) };
        assert_rejected(&device, &layout, &valid);
    }
}
