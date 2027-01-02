//! Calls of the C API as the browser makes them, for tests on the physical GPU.

use crate::buffer::*;
use crate::command::pass::*;
use crate::command::pipeline::descriptor::*;
use crate::command::pipeline::*;
use crate::command::render::NativeRenderRecorder;
use crate::command::*;
use crate::enums::*;
use crate::guard::last_error;
use crate::shader::*;
use crate::texture::*;
use crate::{NativeDevice, POWER_HIGH, discover_hardware_adapter};
use std::ptr;

pub(crate) const ROW: u32 = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
pub(crate) const NO_BLEND: BlendComponent = BlendComponent {
    source: ABSENT,
    destination: ABSENT,
    operation: ABSENT,
};
pub(crate) const DEFAULT_VIEW: NativeTextureViewDescriptor = NativeTextureViewDescriptor {
    format: ABSENT,
    dimension: ABSENT,
    usage: 0,
    aspect: 0,
    base_mip_level: 0,
    mip_level_count: ABSENT,
    base_array_layer: 0,
    array_layer_count: ABSENT,
};

pub(crate) fn ordinal<T: PartialEq>(table: &[T], value: T) -> u32 {
    let index = table.iter().position(|entry| *entry == value);
    index.expect("WebGPU enum value") as u32
}

pub(crate) fn format(value: wgpu::TextureFormat) -> u32 {
    ordinal(TEXTURE_FORMATS, value)
}

pub(crate) fn owned<T>(handle: *mut T) -> Box<T> {
    assert!(!handle.is_null(), "native error: {:?}", last_error());
    unsafe { Box::from_raw(handle) }
}

pub(crate) fn device() -> NativeDevice {
    let adapter = discover_hardware_adapter(POWER_HIGH).expect("physical Vulkan GPU");
    NativeDevice::request(&adapter).expect("Vulkan device")
}

pub(crate) fn buffer(
    device: &NativeDevice,
    size: u64,
    usage: wgpu::BufferUsages,
) -> Box<NativeBuffer> {
    owned(unsafe { wpe_webgpu_buffer_create(device, size, usage.bits(), false) })
}

pub(crate) fn upload(
    device: &NativeDevice,
    data: &[u8],
    usage: wgpu::BufferUsages,
) -> Box<NativeBuffer> {
    let size = data.len() as u64;
    let mut buffer = buffer(device, size, usage | wgpu::BufferUsages::COPY_DST);
    assert!(unsafe { wpe_webgpu_buffer_write(device, &mut *buffer, 0, data.as_ptr(), data.len()) });
    buffer
}

pub(crate) fn floats(values: &[f32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect()
}

pub(crate) fn texture_2d(
    width: u32,
    height: u32,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> NativeTextureDescriptor {
    NativeTextureDescriptor {
        size: Extent {
            width,
            height,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: ordinal(TEXTURE_DIMENSIONS, wgpu::TextureDimension::D2),
        format: ordinal(TEXTURE_FORMATS, format),
        usage: usage.bits(),
        view_formats: ptr::null(),
        view_format_count: 0,
    }
}

pub(crate) fn texture(
    device: &NativeDevice,
    descriptor: &NativeTextureDescriptor,
) -> Box<NativeTexture> {
    owned(unsafe { wpe_webgpu_texture_create(device, descriptor) })
}

pub(crate) fn view(texture: &NativeTexture) -> Box<NativeTextureView> {
    owned(unsafe { wpe_webgpu_texture_create_view(texture, &DEFAULT_VIEW) })
}

pub(crate) fn shader(device: &NativeDevice, source: &str) -> Box<NativeShaderModule> {
    owned(unsafe { wpe_webgpu_shader_module_create(device, source.as_ptr(), source.len()) })
}

/// A stage without an entry point name, as most pages write it.
pub(crate) fn stage(module: &NativeShaderModule) -> StageDescriptor {
    StageDescriptor {
        module,
        entry_point: Text {
            data: ptr::null(),
            length: 0,
        },
        constants: ptr::null(),
        constant_count: 0,
    }
}

pub(crate) fn target(format: wgpu::TextureFormat) -> ColorTarget {
    ColorTarget {
        format: ordinal(TEXTURE_FORMATS, format),
        has_blend: false,
        color: NO_BLEND,
        alpha: NO_BLEND,
        write_mask: wgpu::ColorWrites::ALL.bits(),
    }
}

/// A pipeline of one module without vertex buffers, depth or multisampling.
pub(crate) fn pipeline_descriptor(
    module: &NativeShaderModule,
    fragment: &StageDescriptor,
    targets: &[ColorTarget],
) -> RenderPipelineDescriptor {
    RenderPipelineDescriptor {
        layout: ptr::null(),
        vertex: stage(module),
        buffers: ptr::null(),
        buffer_count: 0,
        fragment,
        targets: targets.as_ptr(),
        target_count: targets.len(),
        topology: ordinal(TOPOLOGIES, wgpu::PrimitiveTopology::TriangleList),
        strip_index_format: ABSENT,
        front_face: ordinal(FRONT_FACES, wgpu::FrontFace::Ccw),
        cull_mode: ordinal(CULL_MODES, None),
        unclipped_depth: false,
        depth_stencil: ptr::null(),
        sample_count: 1,
        sample_mask: u32::MAX,
        alpha_to_coverage: false,
    }
}

pub(crate) fn pipeline(
    device: &NativeDevice,
    descriptor: &RenderPipelineDescriptor,
) -> Box<NativeRenderPipeline> {
    owned(unsafe { wpe_webgpu_render_pipeline_create(device, descriptor) })
}

pub(crate) fn encoder(device: &NativeDevice) -> Box<NativeCommandEncoder> {
    owned(unsafe { wpe_webgpu_command_encoder_create(device) })
}

/// A stored attachment that is cleared, or loaded when there is no color.
pub(crate) fn attachment(view: &NativeTextureView, clear: Option<[f64; 4]>) -> ColorAttachment {
    ColorAttachment {
        view,
        depth_slice: ABSENT,
        resolve_target: ptr::null(),
        load_op: u32::from(clear.is_some()),
        store_op: ordinal(STORE_OPS, wgpu::StoreOp::Store),
        clear: clear.unwrap_or_default(),
    }
}

pub(crate) fn begin_pass(
    encoder: &mut NativeCommandEncoder,
    color: &ColorAttachment,
    depth_stencil: *const DepthStencilAttachment,
) -> Box<NativeRenderRecorder> {
    let descriptor = RenderPassDescriptor {
        colors: color,
        color_count: 1,
        depth_stencil,
        occlusion_queries: ptr::null(),
    };
    owned(unsafe { wpe_webgpu_render_pass_begin(encoder, &descriptor) })
}

pub(crate) fn finish(encoder: &mut NativeCommandEncoder) -> Box<NativeCommandBuffer> {
    owned(unsafe { wpe_webgpu_command_encoder_finish(encoder) })
}

pub(crate) fn submit(device: &NativeDevice, commands: &mut NativeCommandBuffer) -> bool {
    unsafe { wpe_webgpu_queue_submit(device, [ptr::from_mut(commands)].as_ptr(), 1) }
}

pub(crate) fn read_buffer(device: &NativeDevice, source: &NativeBuffer, size: u64) -> Vec<u8> {
    let usage = wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ;
    let mut readback = buffer(device, size, usage);
    let mut encoder = encoder(device);
    assert!(unsafe {
        wpe_webgpu_command_encoder_copy_buffer_to_buffer(
            &mut *encoder,
            source,
            0,
            &*readback,
            0,
            size,
        )
    });
    assert!(
        submit(device, &mut finish(&mut encoder)),
        "{:?}",
        last_error()
    );
    let mut bytes = vec![0; size as usize];
    unsafe {
        assert!(wpe_webgpu_buffer_map(&mut *readback, 1, 0, size));
        let data = bytes.as_mut_ptr();
        assert!(wpe_webgpu_buffer_read_mapped(
            &mut *readback,
            0,
            data,
            bytes.len()
        ));
    }
    bytes
}

/// The texels of a region of a four-byte format, in rows from the top.
pub(crate) fn read_texels(
    device: &NativeDevice,
    source: &NativeTexture,
    [x, y]: [u32; 2],
    [width, height]: [u32; 2],
) -> Vec<[u8; 4]> {
    let size = u64::from(ROW * height);
    let usage = wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
    let staging = buffer(device, size, usage);
    let copy = TextureCopy {
        texture: source,
        mip_level: 0,
        x,
        y,
        z: 0,
        aspect: 0,
    };
    let layout = BufferLayout {
        offset: 0,
        bytes_per_row: ROW,
        rows_per_image: ABSENT,
    };
    let extent = Extent {
        width,
        height,
        depth_or_array_layers: 1,
    };
    let mut encoder = encoder(device);
    assert!(unsafe {
        wpe_webgpu_command_encoder_copy_texture_to_buffer(
            &mut *encoder,
            &copy,
            &*staging,
            &layout,
            &extent,
        )
    });
    assert!(
        submit(device, &mut finish(&mut encoder)),
        "{:?}",
        last_error()
    );
    read_buffer(device, &staging, size)
        .as_chunks::<{ ROW as usize }>()
        .0
        .iter()
        .flat_map(|row| row[..width as usize * 4].as_chunks::<4>().0.to_vec())
        .collect()
}
