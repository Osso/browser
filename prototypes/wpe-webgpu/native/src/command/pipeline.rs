use super::{
    DeviceIdentity, NativeCommandEncoder, NativeDevice, ffi_handle, ffi_success, release,
    with_error_scopes,
};
use crate::shader::NativeShaderModule;
use crate::texture::{NativeTextureView, color_format};

pub struct NativeRenderPipeline {
    pipeline: wgpu::RenderPipeline,
    format: wgpu::TextureFormat,
    identity: DeviceIdentity,
}

/// Both explicit empty layouts and pipeline-derived layouts own the native
/// resource and retain its originating device identity until release.
pub struct NativeBindGroupLayout {
    _layout: wgpu::BindGroupLayout,
    identity: DeviceIdentity,
}

impl NativeBindGroupLayout {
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
            _layout: layout,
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
        eprintln!("WPE WebGPU bind group layout: device poll failed: {error}");
        return false;
    }
    device.identity.is_live()
}

struct Stage<'a> {
    module: &'a wgpu::ShaderModule,
    entry: Option<&'a str>,
}

impl NativeRenderPipeline {
    fn create(
        device: &NativeDevice,
        vertex: Stage<'_>,
        fragment: Stage<'_>,
        format: wgpu::TextureFormat,
    ) -> Option<Self> {
        let pipeline = with_error_scopes(&device.device, || {
            device
                .device
                .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                    label: None,
                    layout: None,
                    vertex: wgpu::VertexState {
                        module: vertex.module,
                        entry_point: vertex.entry,
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    fragment: Some(wgpu::FragmentState {
                        module: fragment.module,
                        entry_point: fragment.entry,
                        compilation_options: Default::default(),
                        targets: &[Some(format.into())],
                    }),
                    primitive: Default::default(),
                    depth_stencil: None,
                    multisample: Default::default(),
                    multiview_mask: None,
                    cache: None,
                })
        })?;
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
        if !self.identity.same_live_device(&encoder.identity) {
            return None;
        }
        let target = view.present_state();
        let view = view.attachment(&encoder.identity)?;
        if view.texture().format() != self.format {
            return None;
        }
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
) -> *mut NativeRenderPipeline {
    ffi_handle(|| {
        let device = unsafe { device.as_ref() }?;
        let format = color_format(format)?;
        let vertex = unsafe { stage(&device.identity, vertex, vertex_entry, vertex_len) }?;
        let fragment = unsafe { stage(&device.identity, fragment, fragment_entry, fragment_len) }?;
        NativeRenderPipeline::create(device, vertex, fragment, format)
    })
}

/// # Safety
/// A non-null device must be live and borrowed for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_empty_bind_group_layout_create(
    device: *const NativeDevice,
) -> *mut NativeBindGroupLayout {
    ffi_handle(|| {
        let device = unsafe { device.as_ref() }?;
        NativeBindGroupLayout::create(device, || {
            device
                .device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: None,
                    entries: &[],
                })
        })
    })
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

    fn uniform_pipeline(device: &NativeDevice) -> *mut NativeRenderPipeline {
        let shader = unsafe {
            wpe_webgpu_shader_module_create(device, UNIFORM_SHADER.as_ptr(), UNIFORM_SHADER.len())
        };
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
            )
        };
        assert!(!pipeline.is_null());
        unsafe { wpe_webgpu_shader_module_release(shader) };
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
                layout: &layout._layout,
                entries,
            })
        })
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
