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
