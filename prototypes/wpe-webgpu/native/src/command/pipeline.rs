pub(super) mod bind_group;
pub(super) mod layout_entries;

pub(crate) use bind_group::NativeBindGroup;

use super::{
    DeviceIdentity, NativeCommandEncoder, NativeDevice, ffi, ffi_handle, ffi_success, release,
    with_error_scopes,
};
use crate::shader::NativeShaderModule;
use crate::texture::{NativeTextureView, color_format};
use layout_entries::{BindGroupLayoutEntry, LayoutError, create_layout};
use std::ptr;

pub struct NativeRenderPipeline {
    pipeline: wgpu::RenderPipeline,
    format: wgpu::TextureFormat,
    identity: DeviceIdentity,
}

/// Explicit and pipeline-derived layouts own the native resource and retain
/// its originating device identity until release.
pub struct NativeBindGroupLayout {
    layout: wgpu::BindGroupLayout,
    identity: DeviceIdentity,
}

impl NativeBindGroupLayout {
    fn for_device(&self, identity: &DeviceIdentity) -> Option<&wgpu::BindGroupLayout> {
        self.identity
            .same_live_device(identity)
            .then_some(&self.layout)
    }

    fn create(
        device: &NativeDevice,
        operation: impl FnOnce() -> wgpu::BindGroupLayout,
    ) -> Option<Self> {
        if !poll_live_device(device) {
            return None;
        }
        let layout = with_error_scopes(&device.device, operation)?;
        if !poll_live_device(device) {
            return None;
        }
        Some(Self {
            layout,
            identity: device.identity.clone(),
        })
    }
}

pub struct NativePipelineLayout {
    layout: wgpu::PipelineLayout,
    identity: DeviceIdentity,
}

impl NativePipelineLayout {
    fn create(device: &NativeDevice, groups: &[Option<&wgpu::BindGroupLayout>]) -> Option<Self> {
        let layout = with_error_scopes(&device.device, || {
            device
                .device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: None,
                    bind_group_layouts: groups,
                    immediate_size: 0,
                })
        })?;
        if !poll_live_device(device) {
            return None;
        }
        Some(Self {
            layout,
            identity: device.identity.clone(),
        })
    }
}

// Device loss is reported separately from error scopes.
fn poll_live_device(device: &NativeDevice) -> bool {
    if !device.identity.is_live() {
        return false;
    }
    if let Err(error) = device.device.poll(wgpu::PollType::Poll) {
        eprintln!("WPE WebGPU pipeline: device poll failed: {error}");
        return false;
    }
    device.identity.is_live()
}

struct Stage<'a> {
    module: &'a wgpu::ShaderModule,
    entry: Option<&'a str>,
}

impl NativeRenderPipeline {
    pub(super) fn for_device(&self, identity: &DeviceIdentity) -> Option<&wgpu::RenderPipeline> {
        self.identity
            .same_live_device(identity)
            .then_some(&self.pipeline)
    }

    fn create(
        device: &NativeDevice,
        vertex: Stage<'_>,
        fragment: Stage<'_>,
        target: wgpu::ColorTargetState,
        layout: Option<&wgpu::PipelineLayout>,
        buffers: &[Option<wgpu::VertexBufferLayout<'_>>],
    ) -> Option<Self> {
        let format = target.format;
        let pipeline = with_error_scopes(&device.device, || {
            device
                .device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: None,
                    layout,
                    vertex: wgpu::VertexState {
                        module: vertex.module,
                        entry_point: vertex.entry,
                        compilation_options: Default::default(),
                        buffers,
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: fragment.module,
                        entry_point: fragment.entry,
                        compilation_options: Default::default(),
                        targets: &[Some(target)],
                    }),
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    multiview_mask: None,
                    cache: None,
                })
        })?;
        if !poll_live_device(device) {
            return None;
        }
        Some(Self {
            pipeline,
            format,
            identity: device.identity.clone(),
        })
    }

    fn draw(
        &self,
        encoder: &mut NativeCommandEncoder,
        view: &NativeTextureView,
        first: u32,
        count: u32,
        clear: wgpu::Color,
    ) -> Option<()> {
        if self.for_device(&encoder.identity).is_none() {
            return None;
        }
        if view.format() != self.format {
            return None;
        }
        let target = view.present_state();
        let view = view.attachment(&encoder.identity)?;
        let end = first.checked_add(count)?;
        encoder.record_stored_color(target, |commands| {
            let mut pass = commands.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.draw(first..end, 0..1);
        })
    }
}

unsafe fn stage<'a>(
    identity: &DeviceIdentity,
    shader: *const NativeShaderModule,
    name: *const u8,
    len: usize,
) -> Option<Stage<'a>> {
    let module = unsafe { shader.as_ref() }?.for_device(identity)?;
    if name.is_null() {
        return (len == 0).then_some(Stage {
            module,
            entry: None,
        });
    }
    if len == 0 || len > isize::MAX as usize {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(name, len) };
    Some(Stage {
        module,
        entry: Some(std::str::from_utf8(bytes).ok()?),
    })
}

pub(super) mod vertex_input;
use vertex_input::{VertexBufferInput, resolve_buffers};

/// # Safety
/// Non-null handles and byte spans must be valid and borrowed for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_pipeline_create(
    device: *const NativeDevice,
    vertex: *const NativeShaderModule,
    vertex_entry: *const u8,
    vertex_len: usize,
    fragment: *const NativeShaderModule,
    fragment_entry: *const u8,
    fragment_len: usize,
    format: u32,
    layout: *const NativePipelineLayout,
) -> *mut NativeRenderPipeline {
    unsafe {
        wpe_webgpu_render_pipeline_create_with_inputs(
            device,
            vertex,
            vertex_entry,
            vertex_len,
            fragment,
            fragment_entry,
            fragment_len,
            format,
            layout,
            ptr::null(),
            0,
            false,
        )
    }
}

/// # Safety
/// Non-null handles and byte spans must be valid and borrowed for the call.
/// Each accepted nonempty buffer or attribute span must refer to a valid array.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_pipeline_create_with_inputs(
    device: *const NativeDevice,
    vertex: *const NativeShaderModule,
    vertex_entry: *const u8,
    vertex_len: usize,
    fragment: *const NativeShaderModule,
    fragment_entry: *const u8,
    fragment_len: usize,
    format: u32,
    layout: *const NativePipelineLayout,
    buffers: *const VertexBufferInput,
    buffer_count: usize,
    premultiplied_blend: bool,
) -> *mut NativeRenderPipeline {
    ffi_handle(|| {
        let device = unsafe { device.as_ref() }?;
        if !poll_live_device(device) {
            return None;
        }
        let layout = unsafe { layout.as_ref() };
        if layout.is_some_and(|layout| !layout.identity.same_live_device(&device.identity)) {
            return None;
        }
        let format = color_format(format)?;
        let vertex = unsafe { stage(&device.identity, vertex, vertex_entry, vertex_len) }?;
        let fragment = unsafe { stage(&device.identity, fragment, fragment_entry, fragment_len) }?;
        let buffers = unsafe { resolve_buffers(&device.device.limits(), buffers, buffer_count) }?;
        let buffers: Vec<_> = buffers.iter().map(|buffer| Some(buffer.layout())).collect();
        let target = wgpu::ColorTargetState {
            format,
            blend: premultiplied_blend.then_some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        };
        NativeRenderPipeline::create(
            device,
            vertex,
            fragment,
            target,
            layout.map(|layout| &layout.layout),
            &buffers,
        )
    })
}

unsafe fn pipeline_groups<'a>(
    device: &NativeDevice,
    groups: *const *const NativeBindGroupLayout,
    count: usize,
) -> Option<Vec<Option<&'a wgpu::BindGroupLayout>>> {
    if count > device.device.limits().max_bind_groups as usize
        || count > isize::MAX as usize / std::mem::size_of::<*const NativeBindGroupLayout>()
    {
        return None;
    }
    if count == 0 {
        return Some(Vec::new());
    }
    if groups.is_null() {
        return None;
    }
    let groups = unsafe { std::slice::from_raw_parts(groups, count) };
    groups
        .iter()
        .map(|group| {
            let group = unsafe { group.as_ref() }?;
            Some(Some(group.for_device(&device.identity)?))
        })
        .collect()
}

/// # Safety
/// Non-null device and group handles must be valid and borrowed for the call.
/// For an accepted nonzero count, a non-null groups pointer must refer to an
/// array of at least count elements.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_pipeline_layout_create(
    device: *const NativeDevice,
    groups: *const *const NativeBindGroupLayout,
    count: usize,
) -> *mut NativePipelineLayout {
    ffi_handle(|| {
        let device = unsafe { device.as_ref() }?;
        if !poll_live_device(device) {
            return None;
        }
        let groups = unsafe { pipeline_groups(device, groups, count) }?;
        NativePipelineLayout::create(device, &groups)
    })
}

/// # Safety
/// A non-null handle must be owned and may only be released once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_pipeline_layout_release(layout: *mut NativePipelineLayout) {
    unsafe { release(layout) };
}

/// # Safety
/// A non-null device must be borrowed for the call. For an accepted nonzero
/// count, entries must refer to an array of at least count elements. A non-null
/// status pointer must be writable and must not overlap the device or entries.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_bind_group_layout_create(
    device: *const NativeDevice,
    entries: *const BindGroupLayoutEntry,
    count: usize,
    descriptor_rejected: *mut bool,
) -> *mut NativeBindGroupLayout {
    let result = ffi(Err(LayoutError::NativeFailure), || {
        let device = unsafe { device.as_ref() }?;
        let layout = unsafe { create_layout(device, entries, count) };
        Some(layout.map(|layout| Box::into_raw(Box::new(layout))))
    });
    if let Some(rejected) = unsafe { descriptor_rejected.as_mut() } {
        *rejected = matches!(result, Err(LayoutError::RejectedDescriptor));
    }
    result.unwrap_or(ptr::null_mut())
}

/// # Safety
/// A non-null device must be live and borrowed for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_empty_bind_group_layout_create(
    device: *const NativeDevice,
) -> *mut NativeBindGroupLayout {
    unsafe { wpe_webgpu_bind_group_layout_create(device, ptr::null(), 0, ptr::null_mut()) }
}

/// # Safety
/// Non-null device and pipeline handles must be live and borrowed for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_pipeline_get_bind_group_layout(
    device: *const NativeDevice,
    pipeline: *const NativeRenderPipeline,
    index: u32,
) -> *mut NativeBindGroupLayout {
    ffi_handle(|| {
        let device = unsafe { device.as_ref() }?;
        let pipeline = unsafe { pipeline.as_ref() }?;
        if !pipeline.identity.same_live_device(&device.identity) {
            return None;
        }
        NativeBindGroupLayout::create(device, || pipeline.pipeline.get_bind_group_layout(index))
    })
}

/// # Safety
/// Non-null handles must be borrowed and allocated for the duration of the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_bind_group_layout_is_valid(
    device: *const NativeDevice,
    layout: *const NativeBindGroupLayout,
) -> bool {
    let (Some(device), Some(layout)) = (unsafe { device.as_ref() }, unsafe { layout.as_ref() })
    else {
        return false;
    };
    layout.identity.same_live_device(&device.identity)
}

/// # Safety
/// A non-null handle must be owned and may only be released once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_bind_group_layout_release(layout: *mut NativeBindGroupLayout) {
    unsafe { release(layout) };
}

/// # Safety
/// All non-null handles must be live and access to the encoder serialized.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_command_encoder_draw(
    encoder: *mut NativeCommandEncoder,
    pipeline: *const NativeRenderPipeline,
    view: *const NativeTextureView,
    first_vertex: u32,
    vertex_count: u32,
    r: f64,
    g: f64,
    b: f64,
    a: f64,
) -> bool {
    ffi_success(|| {
        if ![r, g, b, a].iter().all(|c| c.is_finite()) {
            return None;
        }
        unsafe { pipeline.as_ref() }?.draw(
            unsafe { encoder.as_mut() }?,
            unsafe { view.as_ref() }?,
            first_vertex,
            vertex_count,
            wgpu::Color { r, g, b, a },
        )
    })
}

/// # Safety
/// A non-null handle must be owned and may only be released once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_pipeline_release(pipeline: *mut NativeRenderPipeline) {
    unsafe { release(pipeline) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shader::{wpe_webgpu_shader_module_create, wpe_webgpu_shader_module_release};
    use crate::{POWER_HIGH, discover_hardware_adapter, wpe_webgpu_device_mark_destroyed};
    use std::ptr;

    const RGBA8: u32 = 1;
    const UNIFORM_SHADER: &str = "
        @group(0) @binding(0) var<uniform> color: vec4<f32>;
        @vertex fn vs() -> @builtin(position) vec4<f32> {
            return vec4<f32>(0.0, 0.0, 0.0, 1.0);
        }
        @fragment fn fs() -> @location(0) vec4<f32> { return color; }
    ";

    fn hardware_device() -> NativeDevice {
        let adapter =
            discover_hardware_adapter(POWER_HIGH).expect("physical Vulkan adapter unavailable");
        let device = NativeDevice::request(&adapter).expect("could not request Vulkan device");
        println!(
            "Bind group layout test GPU: {}",
            device.device.adapter_info().name
        );
        device
    }

    fn create_uniform_pipeline(
        device: &NativeDevice,
        layout: *const NativePipelineLayout,
    ) -> *mut NativeRenderPipeline {
        create_shader_pipeline(device, layout, UNIFORM_SHADER)
    }

    fn create_shader_pipeline(
        device: &NativeDevice,
        layout: *const NativePipelineLayout,
        source: &str,
    ) -> *mut NativeRenderPipeline {
        let shader =
            unsafe { wpe_webgpu_shader_module_create(device, source.as_ptr(), source.len()) };
        assert!(!shader.is_null());
        let pipeline = unsafe {
            wpe_webgpu_render_pipeline_create(
                device,
                shader,
                ptr::null(),
                0,
                shader,
                ptr::null(),
                0,
                RGBA8,
                layout,
            )
        };
        unsafe { wpe_webgpu_shader_module_release(shader) };
        pipeline
    }

    fn uniform_pipeline(device: &NativeDevice) -> *mut NativeRenderPipeline {
        let pipeline = create_uniform_pipeline(device, ptr::null());
        assert!(!pipeline.is_null());
        pipeline
    }

    fn create_bind_group(
        device: &NativeDevice,
        layout: &NativeBindGroupLayout,
        entries: &[wgpu::BindGroupEntry<'_>],
    ) -> Option<wgpu::BindGroup> {
        with_error_scopes(&device.device, || {
            device.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &layout.layout,
                entries,
            })
        })
    }

    fn explicit_group(
        device: &NativeDevice,
        entries: &[BindGroupLayoutEntry],
    ) -> Box<NativeBindGroupLayout> {
        let mut rejected = true;
        let group = unsafe {
            wpe_webgpu_bind_group_layout_create(
                device,
                entries.as_ptr(),
                entries.len(),
                &mut rejected,
            )
        };
        assert!(!rejected);
        assert!(!group.is_null());
        unsafe { Box::from_raw(group) }
    }

    fn explicit_pipeline(
        device: &NativeDevice,
        group: &NativeBindGroupLayout,
        source: &str,
    ) -> Option<Box<NativeRenderPipeline>> {
        let groups = [ptr::from_ref(group)];
        unsafe {
            let layout = wpe_webgpu_pipeline_layout_create(device, groups.as_ptr(), 1);
            assert!(!layout.is_null());
            let pipeline = create_shader_pipeline(device, layout, source);
            wpe_webgpu_pipeline_layout_release(layout);
            (!pipeline.is_null()).then(|| Box::from_raw(pipeline))
        }
    }

    fn layout_entry(binding: u32, visibility: u32, kind: u32) -> BindGroupLayoutEntry {
        BindGroupLayoutEntry {
            binding,
            visibility,
            kind,
            has_dynamic_offset: 0,
            min_binding_size: 0,
        }
    }

    fn buffer_entry(
        binding: u32,
        visibility: u32,
        kind: u32,
        dynamic: bool,
        size: u64,
    ) -> BindGroupLayoutEntry {
        BindGroupLayoutEntry {
            has_dynamic_offset: u32::from(dynamic),
            min_binding_size: size,
            ..layout_entry(binding, visibility, kind)
        }
    }

    #[test]
    fn site_bind_group_layouts_create_all_ten_observed_shapes() {
        use layout_entries::*;
        let device = hardware_device();
        let fragment_texture = layout_entry(0, 2, FLOAT_TEXTURE_2D);
        let fragment_sampler = layout_entry(1, 2, FILTERING_SAMPLER);
        let layouts = [
            vec![buffer_entry(0, 3, UNIFORM_BUFFER, true, 0)],
            vec![buffer_entry(0, 2, UNIFORM_BUFFER, true, 0)],
            vec![
                fragment_texture,
                fragment_sampler,
                buffer_entry(2, 2, UNIFORM_BUFFER, false, 0),
            ],
            vec![buffer_entry(0, 1, UNIFORM_BUFFER, true, 0)],
            vec![
                buffer_entry(0, 3, READ_ONLY_STORAGE_BUFFER, true, 0),
                buffer_entry(1, 2, UNIFORM_BUFFER, true, 304),
            ],
            vec![
                fragment_texture,
                fragment_sampler,
                buffer_entry(2, 2, UNIFORM_BUFFER, true, 0),
            ],
            vec![buffer_entry(0, 3, UNIFORM_BUFFER, true, 32)],
            vec![buffer_entry(0, 3, UNIFORM_BUFFER, true, 256)],
            vec![buffer_entry(0, 2, UNIFORM_BUFFER, false, 0)],
            vec![
                buffer_entry(0, 3, UNIFORM_BUFFER, false, 1360),
                layout_entry(1, 2, UNFILTERABLE_FLOAT_TEXTURE_2D),
                layout_entry(2, 2, UNFILTERABLE_FLOAT_TEXTURE_2D),
            ],
        ];
        for entries in layouts {
            let layout = explicit_group(&device, &entries);
            assert!(unsafe { wpe_webgpu_bind_group_layout_is_valid(&device, &*layout) });
            assert!(create_bind_group(&device, &layout, &[]).is_none());
        }
    }

    #[test]
    fn site_bind_group_layouts_reject_bad_descriptors_and_distinguish_device_loss() {
        use layout_entries::*;
        let mut device = hardware_device();
        let entry = layout_entry(0, 3, UNIFORM_BUFFER);
        let invalid_entries = [
            vec![layout_entry(0, 16, UNIFORM_BUFFER)],
            vec![layout_entry(0, 3, u32::MAX)],
            vec![buffer_entry(0, 3, FILTERING_SAMPLER, true, 16)],
            vec![entry, entry],
        ];
        let mut rejected = false;
        for entries in invalid_entries {
            let layout = unsafe {
                wpe_webgpu_bind_group_layout_create(
                    &device,
                    entries.as_ptr(),
                    entries.len(),
                    &mut rejected,
                )
            };
            assert!(layout.is_null() && rejected);
        }
        for (entries, count) in [(ptr::null(), 1), (&raw const entry, usize::MAX)] {
            let layout = unsafe {
                wpe_webgpu_bind_group_layout_create(&device, entries, count, &mut rejected)
            };
            assert!(layout.is_null() && rejected);
        }
        unsafe { wpe_webgpu_device_mark_destroyed(&mut device) };
        let layout =
            unsafe { wpe_webgpu_bind_group_layout_create(&device, &entry, 1, &mut rejected) };
        assert!(layout.is_null() && !rejected);
    }

    fn test_buffer(device: &NativeDevice, usage: wgpu::BufferUsages, size: u64) -> wgpu::Buffer {
        device.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage,
            mapped_at_creation: false,
        })
    }

    #[test]
    fn site_bind_group_layouts_preserve_dynamic_storage_and_uniform_requirements() {
        use layout_entries::*;
        const SHADER: &str = "
            @group(0) @binding(0) var<storage, read> pos: vec4<f32>;
            @group(0) @binding(1) var<uniform> colors: array<vec4<f32>, 19>;
            @vertex fn vs() -> @builtin(position) vec4<f32> { return pos; }
            @fragment fn fs() -> @location(0) vec4<f32> { return pos + colors[18]; }
        ";
        let device = hardware_device();
        let storage = buffer_entry(0, 3, READ_ONLY_STORAGE_BUFFER, true, 0);
        let uniform = buffer_entry(1, 2, UNIFORM_BUFFER, true, 304);
        let layout = explicit_group(&device, &[storage, uniform]);
        let pipeline =
            explicit_pipeline(&device, &layout, SHADER).expect("dynamic storage/uniform pipeline");
        let storage_buffer = test_buffer(&device, wgpu::BufferUsages::STORAGE, 16);
        let uniform_buffer = test_buffer(&device, wgpu::BufferUsages::UNIFORM, 304);
        let short_uniform = test_buffer(&device, wgpu::BufferUsages::UNIFORM, 16);
        let resources = [
            wgpu::BindGroupEntry {
                binding: 0,
                resource: storage_buffer.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: uniform_buffer.as_entire_binding(),
            },
        ];
        let group = create_bind_group(&device, &layout, &resources).expect("matching resources");
        assert!(draw_with_group(&device, &pipeline, &group, &[0, 0]).is_some());
        assert!(draw_with_group(&device, &pipeline, &group, &[0]).is_none());
        let mismatched = [
            resources[0].clone(),
            wgpu::BindGroupEntry {
                binding: 1,
                resource: short_uniform.as_entire_binding(),
            },
        ];
        assert!(create_bind_group(&device, &layout, &mismatched).is_none());
        let wrong_visibility = explicit_group(
            &device,
            &[
                BindGroupLayoutEntry {
                    visibility: 2,
                    ..storage
                },
                uniform,
            ],
        );
        assert!(explicit_pipeline(&device, &wrong_visibility, SHADER).is_none());
        let wrong_type = explicit_group(
            &device,
            &[
                BindGroupLayoutEntry {
                    kind: UNIFORM_BUFFER,
                    ..storage
                },
                uniform,
            ],
        );
        assert!(explicit_pipeline(&device, &wrong_type, SHADER).is_none());
    }

    fn test_texture(
        device: &NativeDevice,
        format: wgpu::TextureFormat,
        usage: wgpu::TextureUsages,
    ) -> wgpu::TextureView {
        let texture = device.device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage,
            view_formats: &[],
        });
        texture.create_view(&Default::default())
    }

    fn draw_with_group(
        device: &NativeDevice,
        pipeline: &NativeRenderPipeline,
        group: &wgpu::BindGroup,
        offsets: &[u32],
    ) -> Option<wgpu::CommandBuffer> {
        let view = test_texture(
            device,
            pipeline.format,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        );
        with_error_scopes(&device.device, || {
            let mut encoder = device.device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                pass.set_pipeline(&pipeline.pipeline);
                pass.set_bind_group(0, group, offsets);
                pass.draw(0..3, 0..1);
            }
            encoder.finish()
        })
    }

    #[test]
    fn site_bind_group_layouts_preserve_filterable_and_unfilterable_texture_types() {
        use layout_entries::*;
        const SHADER: &str = "
            @group(0) @binding(0) var image_tex: texture_2d<f32>;
            @group(0) @binding(1) var tex_sampler: sampler;
            @group(0) @binding(2) var<uniform> scale: vec4<f32>;
            @vertex fn vs() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); }
            @fragment fn fs() -> @location(0) vec4<f32> { return textureSample(image_tex, tex_sampler, vec2<f32>(0.5)) * scale; }
        ";
        let device = hardware_device();
        let texture = layout_entry(0, 2, FLOAT_TEXTURE_2D);
        let sampler = layout_entry(1, 2, FILTERING_SAMPLER);
        let uniform = buffer_entry(2, 2, UNIFORM_BUFFER, false, 0);
        let layout = explicit_group(&device, &[texture, sampler, uniform]);
        let pipeline =
            explicit_pipeline(&device, &layout, SHADER).expect("sampled texture pipeline");
        let filterable = test_texture(
            &device,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let unfilterable = test_texture(
            &device,
            wgpu::TextureFormat::Rgba32Float,
            wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let linear_sampler = device.device.create_sampler(&wgpu::SamplerDescriptor {
            mag_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let buffer = test_buffer(&device, wgpu::BufferUsages::UNIFORM, 16);
        let resources = [
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&filterable),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::Sampler(&linear_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: buffer.as_entire_binding(),
            },
        ];
        let group = create_bind_group(&device, &layout, &resources)
            .expect("filterable texture and sampler");
        assert!(draw_with_group(&device, &pipeline, &group, &[]).is_some());
        let resources = [
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&unfilterable),
            },
            resources[1].clone(),
            resources[2].clone(),
        ];
        assert!(create_bind_group(&device, &layout, &resources).is_none());
        let wrong_layout = explicit_group(
            &device,
            &[
                BindGroupLayoutEntry {
                    kind: UNFILTERABLE_FLOAT_TEXTURE_2D,
                    ..texture
                },
                sampler,
                uniform,
            ],
        );
        assert!(explicit_pipeline(&device, &wrong_layout, SHADER).is_none());
    }

    #[test]
    fn site_bind_group_layouts_accept_unfilterable_texture_load_pipeline() {
        use layout_entries::*;
        const SHADER: &str = "
            @group(0) @binding(0) var<uniform> values: array<vec4<f32>, 85>;
            @group(0) @binding(1) var a: texture_2d<f32>;
            @group(0) @binding(2) var b: texture_2d<f32>;
            @vertex fn vs() -> @builtin(position) vec4<f32> { return values[0]; }
            @fragment fn fs() -> @location(0) vec4<f32> {
                return values[84] + textureLoad(a, vec2<i32>(0), 0) + textureLoad(b, vec2<i32>(0), 0);
            }
        ";
        let device = hardware_device();
        let layout = explicit_group(
            &device,
            &[
                buffer_entry(0, 3, UNIFORM_BUFFER, false, 1360),
                layout_entry(1, 2, UNFILTERABLE_FLOAT_TEXTURE_2D),
                layout_entry(2, 2, UNFILTERABLE_FLOAT_TEXTURE_2D),
            ],
        );
        let pipeline =
            explicit_pipeline(&device, &layout, SHADER).expect("unfilterable texture pipeline");
        let first = test_texture(
            &device,
            wgpu::TextureFormat::Rgba32Float,
            wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let second = test_texture(
            &device,
            wgpu::TextureFormat::Rgba32Float,
            wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let uniform = test_buffer(&device, wgpu::BufferUsages::UNIFORM, 1360);
        let entries = [
            wgpu::BindGroupEntry {
                binding: 0,
                resource: uniform.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&first),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(&second),
            },
        ];
        let group =
            create_bind_group(&device, &layout, &entries).expect("unfilterable texture resources");
        assert!(draw_with_group(&device, &pipeline, &group, &[]).is_some());
    }

    #[test]
    fn pipeline_layouts_distinguish_explicit_empty_from_automatic() {
        let device = hardware_device();
        unsafe {
            let empty = wpe_webgpu_pipeline_layout_create(&device, ptr::null(), 0);
            assert!(!empty.is_null());
            assert!(create_uniform_pipeline(&device, empty).is_null());
            let automatic = uniform_pipeline(&device);
            wpe_webgpu_render_pipeline_release(automatic);
            wpe_webgpu_pipeline_layout_release(empty);
        }
    }

    #[test]
    fn pipeline_layouts_preserve_group_order_and_reject_invalid_handles() {
        let mut device = hardware_device();
        let foreign = hardware_device();
        let uniform = NativeBindGroupLayout::create(&device, || {
            device
                .device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: None,
                    entries: &[wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: wgpu::BufferSize::new(16),
                        },
                        count: None,
                    }],
                })
        })
        .expect("explicit uniform layout");
        unsafe {
            let empty = wpe_webgpu_empty_bind_group_layout_create(&device);
            assert!(!empty.is_null());
            let groups = [ptr::from_ref(&uniform), empty.cast_const()];
            let layout = wpe_webgpu_pipeline_layout_create(&device, groups.as_ptr(), groups.len());
            assert!(!layout.is_null());
            let reversed = [groups[1], groups[0]];
            let wrong_order =
                wpe_webgpu_pipeline_layout_create(&device, reversed.as_ptr(), reversed.len());
            assert!(!wrong_order.is_null());
            assert!(create_uniform_pipeline(&device, wrong_order).is_null());
            wpe_webgpu_pipeline_layout_release(wrong_order);

            assert!(
                wpe_webgpu_pipeline_layout_create(&foreign, groups.as_ptr(), groups.len())
                    .is_null()
            );
            assert!(create_uniform_pipeline(&foreign, layout).is_null());
            assert!(wpe_webgpu_pipeline_layout_create(&device, ptr::null(), 1).is_null());
            assert!(
                wpe_webgpu_pipeline_layout_create(&device, [ptr::null()].as_ptr(), 1).is_null()
            );
            let over_limit = device.device.limits().max_bind_groups as usize + 1;
            assert!(
                wpe_webgpu_pipeline_layout_create(&device, groups.as_ptr(), over_limit).is_null()
            );
            assert!(
                wpe_webgpu_pipeline_layout_create(&device, groups.as_ptr(), usize::MAX).is_null()
            );
            wpe_webgpu_bind_group_layout_release(empty);
            drop(uniform);

            let pipeline = create_uniform_pipeline(&device, layout);
            assert!(!pipeline.is_null());
            wpe_webgpu_render_pipeline_release(pipeline);
            let shader = wpe_webgpu_shader_module_create(
                &device,
                UNIFORM_SHADER.as_ptr(),
                UNIFORM_SHADER.len(),
            );
            assert!(!shader.is_null());
            let before_loss = wpe_webgpu_empty_bind_group_layout_create(&device);
            assert!(!before_loss.is_null());
            wpe_webgpu_device_mark_destroyed(&mut device);
            assert!(wpe_webgpu_pipeline_layout_create(&device, ptr::null(), 0).is_null());
            assert!(
                wpe_webgpu_pipeline_layout_create(&device, [before_loss.cast_const()].as_ptr(), 1)
                    .is_null()
            );
            assert!(
                wpe_webgpu_render_pipeline_create(
                    &device,
                    shader,
                    ptr::null(),
                    0,
                    shader,
                    ptr::null(),
                    0,
                    RGBA8,
                    layout
                )
                .is_null()
            );
            wpe_webgpu_bind_group_layout_release(before_loss);
            wpe_webgpu_shader_module_release(shader);
            wpe_webgpu_pipeline_layout_release(layout);
        }
    }

    #[test]
    fn bind_group_layouts_preserve_real_uniform_binding_requirements() {
        let device = hardware_device();
        let pipeline = uniform_pipeline(&device);
        let empty = unsafe { wpe_webgpu_empty_bind_group_layout_create(&device) };
        let derived =
            unsafe { wpe_webgpu_render_pipeline_get_bind_group_layout(&device, pipeline, 0) };
        let second =
            unsafe { wpe_webgpu_render_pipeline_get_bind_group_layout(&device, pipeline, 0) };
        assert!(!empty.is_null());
        assert!(!derived.is_null());
        assert!(!second.is_null());
        unsafe {
            wpe_webgpu_bind_group_layout_release(second);
            wpe_webgpu_render_pipeline_release(pipeline);
        }
        let buffer = device.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 16, // WGSL vec4<f32>
            usage: wgpu::BufferUsages::UNIFORM,
            mapped_at_creation: false,
        });
        let entries = [wgpu::BindGroupEntry {
            binding: 0,
            resource: buffer.as_entire_binding(),
        }];
        let (empty_layout, derived_layout) = unsafe { (&*empty, &*derived) };
        assert!(create_bind_group(&device, derived_layout, &entries).is_some());
        assert!(create_bind_group(&device, derived_layout, &[]).is_none());
        assert!(create_bind_group(&device, empty_layout, &[]).is_some());
        assert!(create_bind_group(&device, empty_layout, &entries).is_none());
        unsafe {
            wpe_webgpu_bind_group_layout_release(empty);
            wpe_webgpu_bind_group_layout_release(derived);
        }
    }

    #[test]
    fn bind_group_layouts_reject_invalid_index_foreign_and_lost_devices() {
        let mut device = hardware_device();
        let foreign = hardware_device();
        let pipeline = uniform_pipeline(&device);
        let max_index = device.device.limits().max_bind_groups;
        unsafe {
            assert!(
                wpe_webgpu_render_pipeline_get_bind_group_layout(&foreign, pipeline, 0).is_null()
            );
            assert!(
                wpe_webgpu_render_pipeline_get_bind_group_layout(&device, pipeline, max_index)
                    .is_null()
            );
            assert!(
                wpe_webgpu_render_pipeline_get_bind_group_layout(&device, pipeline, u32::MAX)
                    .is_null()
            );
            let layout = wpe_webgpu_render_pipeline_get_bind_group_layout(&device, pipeline, 0);
            assert!(
                !layout.is_null(),
                "invalid lookup must not invalidate the pipeline"
            );
            let unused = wpe_webgpu_render_pipeline_get_bind_group_layout(&device, pipeline, 1);
            assert!(!unused.is_null());
            assert!(create_bind_group(&device, &*unused, &[]).is_some());
            wpe_webgpu_device_mark_destroyed(&mut device);
            assert!(wpe_webgpu_empty_bind_group_layout_create(&device).is_null());
            assert!(
                wpe_webgpu_render_pipeline_get_bind_group_layout(&device, pipeline, 0).is_null()
            );
            wpe_webgpu_bind_group_layout_release(unused);
            wpe_webgpu_bind_group_layout_release(layout);
            wpe_webgpu_render_pipeline_release(pipeline);
        }
        // Exercise wgpu's device-loss callback, not just the ABI's explicit flag.
        let before_loss = unsafe { wpe_webgpu_empty_bind_group_layout_create(&foreign) };
        assert!(unsafe { wpe_webgpu_bind_group_layout_is_valid(&foreign, before_loss) });
        foreign.device.destroy();
        assert!(unsafe { wpe_webgpu_empty_bind_group_layout_create(&foreign) }.is_null());
        assert!(!unsafe { wpe_webgpu_bind_group_layout_is_valid(&foreign, before_loss) });
        unsafe { wpe_webgpu_bind_group_layout_release(before_loss) };
    }
}
