use super::*;
use crate::buffer::{
    wpe_webgpu_buffer_create, wpe_webgpu_buffer_map, wpe_webgpu_buffer_read_mapped,
    wpe_webgpu_buffer_write,
};
use crate::command::pipeline::{
    bind_group::{BindGroupEntry, wpe_webgpu_bind_group_create},
    layout_entries::{BindGroupLayoutEntry, UNIFORM_BUFFER},
    vertex_input::{VertexAttributeInput, VertexBufferInput},
    wpe_webgpu_bind_group_layout_create, wpe_webgpu_pipeline_layout_create,
    wpe_webgpu_render_pipeline_create, wpe_webgpu_render_pipeline_create_with_inputs,
};
use crate::command::{
    NativeCommandBuffer, wpe_webgpu_command_encoder_copy_texture_to_buffer, wpe_webgpu_queue_submit,
};
use crate::shader::wpe_webgpu_shader_module_create;
use crate::texture::{
    NativeTexture, NativeTextureDescriptor, wpe_webgpu_texture_create,
    wpe_webgpu_texture_create_view, wpe_webgpu_texture_destroy,
};
use crate::{NativeDevice, POWER_HIGH, discover_hardware_adapter};
use std::ptr;

const WIDTH: u32 = 4;
const HEIGHT: u32 = 2;
const STRIDE: u32 = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
const READ_SIZE: u64 = (STRIDE + WIDTH * 4) as u64;

fn device() -> NativeDevice {
    let adapter = discover_hardware_adapter(POWER_HIGH).expect("physical Vulkan GPU");
    NativeDevice::request(&adapter).expect("Vulkan device")
}

fn buffer(device: &NativeDevice, size: u64, usage: wgpu::BufferUsages) -> Box<NativeBuffer> {
    let raw = unsafe { wpe_webgpu_buffer_create(device, size, usage.bits(), false) };
    assert!(!raw.is_null());
    unsafe { Box::from_raw(raw) }
}

fn texture(device: &NativeDevice) -> Box<NativeTexture> {
    let descriptor = NativeTextureDescriptor {
        width: WIDTH,
        height: HEIGHT,
        depth_or_array_layers: 1,
        mip_level_count: 1,
        sample_count: 1,
        dimension: 2,
        format: 1,
        usage: (wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC).bits(),
    };
    let raw = unsafe { wpe_webgpu_texture_create(device, &descriptor) };
    assert!(!raw.is_null());
    unsafe { Box::from_raw(raw) }
}

fn view(texture: &NativeTexture) -> Box<NativeTextureView> {
    let raw = unsafe { wpe_webgpu_texture_create_view(texture) };
    assert!(!raw.is_null());
    unsafe { Box::from_raw(raw) }
}

const SHADER: &str = r#"
@vertex fn vs(@builtin(vertex_index) vertex: u32, @builtin(instance_index) instance: u32)
 -> @builtin(position) vec4<f32> {
    let positions = array(vec2(-1.0, -1.0), vec2(3.0, -1.0), vec2(-1.0, 3.0));
    let position = positions[vertex % 3u];
    if (vertex < 3u || instance != vertex / 3u) { return vec4(0.0, 0.0, 0.0, 1.0); }
    return vec4(position, 0.0, 1.0);
}
@fragment fn red() -> @location(0) vec4<f32> { return vec4(1.0, 0.0, 0.0, 1.0); }
@fragment fn green() -> @location(0) vec4<f32> { return vec4(0.0, 1.0, 0.0, 1.0); }
"#;

fn pipeline(device: &NativeDevice, fragment: &[u8]) -> Box<NativeRenderPipeline> {
    let shader = unsafe { wpe_webgpu_shader_module_create(device, SHADER.as_ptr(), SHADER.len()) };
    assert!(!shader.is_null());
    let shader = unsafe { Box::from_raw(shader) };
    let pipeline = unsafe {
        wpe_webgpu_render_pipeline_create(
            device,
            &*shader,
            b"vs".as_ptr(),
            2,
            &*shader,
            fragment.as_ptr(),
            fragment.len(),
            1,
            ptr::null(),
        )
    };
    assert!(!pipeline.is_null());
    unsafe { Box::from_raw(pipeline) }
}

fn begin(
    encoder: &mut NativeCommandEncoder,
    view: &NativeTextureView,
    load: bool,
) -> Box<NativeRenderPass> {
    let pass = unsafe { wpe_webgpu_pass_create(encoder, view, load, 0.0, 0.0, 1.0, 1.0) };
    assert!(!pass.is_null());
    unsafe { Box::from_raw(pass) }
}

fn read_pixels(
    device: &NativeDevice,
    encoder: &mut NativeCommandEncoder,
    texture: &NativeTexture,
) -> Vec<u8> {
    let usage = wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ;
    let mut destination = buffer(device, READ_SIZE, usage);
    let mut bytes = vec![0; READ_SIZE as usize];
    unsafe {
        assert!(wpe_webgpu_command_encoder_copy_texture_to_buffer(
            encoder,
            texture,
            &*destination,
            0,
            0,
            WIDTH,
            HEIGHT,
            0,
            STRIDE
        ));
        let mut command = encoder.finish().expect("finish");
        let command_list: [*mut NativeCommandBuffer; 1] = [&mut command];
        assert!(wpe_webgpu_queue_submit(device, command_list.as_ptr(), 1));
        assert!(wpe_webgpu_buffer_map(&mut *destination, 1, 0, READ_SIZE));
        assert!(wpe_webgpu_buffer_read_mapped(
            &mut *destination,
            0,
            bytes.as_mut_ptr(),
            bytes.len()
        ));
    }
    bytes
}

#[test]
fn ordered_draws_and_load_preserve_pixels_after_resource_release() {
    let device = device();
    let texture = texture(&device);
    let view = view(&texture);
    let mut encoder = NativeCommandEncoder::create(&device).unwrap();
    let mut pass = begin(&mut encoder, &view, false);
    let red = pipeline(&device, b"red");
    let green = pipeline(&device, b"green");
    let vertices = buffer(&device, 16, wgpu::BufferUsages::VERTEX);
    let mut indices = buffer(
        &device,
        16,
        wgpu::BufferUsages::INDEX | wgpu::BufferUsages::COPY_DST,
    );
    // Offset by two bytes and first_index by one element, then base_vertex = -1.
    let data: Vec<u8> = [0u16, 0, 7, 8, 9, 0, 0, 0]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    unsafe {
        assert!(wpe_webgpu_buffer_write(
            &device,
            &mut *indices,
            0,
            data.as_ptr(),
            data.len()
        ));
        assert!(wpe_webgpu_pass_set_pipeline(&mut *pass, &*red));
        assert!(wpe_webgpu_pass_set_vertex_buffer(
            &mut *pass, 0, &*vertices, 4, 8, true
        ));
        assert!(wpe_webgpu_pass_set_vertex_buffer(
            &mut *pass,
            0,
            ptr::null(),
            0,
            0,
            false
        ));
        assert!(wpe_webgpu_pass_set_viewport(
            &mut *pass, 0.0, 0.0, 2.0, 2.0, 0.0, 1.0
        ));
        assert!(wpe_webgpu_pass_draw(&mut *pass, 3, 1, 3, 1));
        assert!(wpe_webgpu_pass_set_pipeline(&mut *pass, &*green));
        assert!(wpe_webgpu_pass_set_viewport(
            &mut *pass, 2.0, 0.0, 2.0, 2.0, 0.0, 1.0
        ));
        assert!(wpe_webgpu_pass_set_scissor(&mut *pass, 2, 0, 1, 2));
        assert!(wpe_webgpu_pass_set_index_buffer(
            &mut *pass, &*indices, 2, 2, 8, true
        ));
        assert!(wpe_webgpu_pass_draw_indexed(&mut *pass, 3, 1, 1, -1, 2));
        drop((red, green, vertices, indices));
        assert!(wpe_webgpu_pass_end(&mut *pass, &mut encoder));
        assert!(!wpe_webgpu_pass_end(&mut *pass, &mut encoder));
    }
    let mut load = begin(&mut encoder, &view, true);
    drop(view);
    assert!(unsafe { wpe_webgpu_pass_end(&mut *load, &mut encoder) });
    let bytes = read_pixels(&device, &mut encoder, &texture);
    let expected = [
        [255, 0, 0, 255],
        [255, 0, 0, 255],
        [0, 255, 0, 255],
        [0, 0, 255, 255],
    ]
    .concat();
    for row in 0..HEIGHT as usize {
        let start = row * STRIDE as usize;
        assert_eq!(&bytes[start..start + WIDTH as usize * 4], expected);
    }
}

const DYNAMIC_SHADER: &str = r#"
@group(0) @binding(0) var<uniform> color: vec4<f32>;
@vertex fn vs(@location(0) position: vec2<f32>) -> @builtin(position) vec4<f32> {
    return vec4(position, 0.0, 1.0);
}
@fragment fn fs() -> @location(0) vec4<f32> { return color; }
"#;

fn dynamic_group(
    device: &NativeDevice,
    uniforms: &NativeBuffer,
) -> (Box<NativeBindGroup>, Box<NativeRenderPipeline>) {
    let entry = BindGroupLayoutEntry {
        binding: 0,
        visibility: wgpu::ShaderStages::FRAGMENT.bits(),
        kind: UNIFORM_BUFFER,
        has_dynamic_offset: 1,
        min_binding_size: 16,
    };
    let binding = BindGroupEntry {
        binding: 0,
        buffer: uniforms,
        offset: 0,
        size: 16,
        has_size: true,
        texture_view: ptr::null(),
        sampler: ptr::null(),
    };
    unsafe {
        let layout = wpe_webgpu_bind_group_layout_create(device, &entry, 1, ptr::null_mut());
        assert!(!layout.is_null());
        let layout = Box::from_raw(layout);
        let pipeline_layout =
            wpe_webgpu_pipeline_layout_create(device, [ptr::from_ref(&*layout)].as_ptr(), 1);
        assert!(!pipeline_layout.is_null());
        let pipeline_layout = Box::from_raw(pipeline_layout);
        let group = wpe_webgpu_bind_group_create(device, &*layout, &binding, 1, ptr::null_mut());
        assert!(!group.is_null());
        (
            Box::from_raw(group),
            position_pipeline(device, &pipeline_layout),
        )
    }
}

fn position_pipeline(
    device: &NativeDevice,
    layout: &super::super::pipeline::NativePipelineLayout,
) -> Box<NativeRenderPipeline> {
    let attribute = VertexAttributeInput {
        format: 2,
        offset: 0,
        shader_location: 0,
    };
    let input = VertexBufferInput {
        array_stride: 8,
        per_instance: false,
        attributes: &attribute,
        attribute_count: 1,
    };
    unsafe {
        let shader =
            wpe_webgpu_shader_module_create(device, DYNAMIC_SHADER.as_ptr(), DYNAMIC_SHADER.len());
        assert!(!shader.is_null());
        let shader = Box::from_raw(shader);
        let pipeline = wpe_webgpu_render_pipeline_create_with_inputs(
            device,
            &*shader,
            b"vs".as_ptr(),
            2,
            &*shader,
            b"fs".as_ptr(),
            2,
            1,
            layout,
            &input,
            1,
            false,
        );
        assert!(!pipeline.is_null());
        Box::from_raw(pipeline)
    }
}

fn upload<const N: usize>(
    device: &NativeDevice,
    buffer: &mut NativeBuffer,
    offset: u64,
    data: [[u8; 4]; N],
) {
    let bytes = data.as_flattened();
    assert!(unsafe {
        wpe_webgpu_buffer_write(device, buffer, offset, bytes.as_ptr(), bytes.len())
    });
}

#[test]
fn dynamic_offsets_are_copied_for_each_draw_and_vertex_and_uint32_index_ranges_are_used() {
    let device = device();
    let texture = texture(&device);
    let view = view(&texture);
    let mut encoder = NativeCommandEncoder::create(&device).unwrap();
    let mut pass = begin(&mut encoder, &view, false);
    let stride = device.device.limits().min_uniform_buffer_offset_alignment;
    let usage = wgpu::BufferUsages::COPY_DST;
    let mut uniforms = buffer(
        &device,
        u64::from(stride) + 16,
        usage | wgpu::BufferUsages::UNIFORM,
    );
    let mut vertices = buffer(&device, 32, usage | wgpu::BufferUsages::VERTEX);
    let mut indices = buffer(&device, 16, usage | wgpu::BufferUsages::INDEX);
    upload(
        &device,
        &mut uniforms,
        0,
        [1.0f32, 0.0, 0.0, 1.0].map(f32::to_le_bytes),
    );
    upload(
        &device,
        &mut uniforms,
        u64::from(stride),
        [0.0f32, 1.0, 0.0, 1.0].map(f32::to_le_bytes),
    );
    upload(
        &device,
        &mut vertices,
        8,
        [-1.0f32, -1.0, 3.0, -1.0, -1.0, 3.0].map(f32::to_le_bytes),
    );
    upload(&device, &mut indices, 4, [0u32, 1, 2].map(u32::to_le_bytes));
    let (group, pipeline) = dynamic_group(&device, &uniforms);
    unsafe {
        assert!(wpe_webgpu_pass_set_pipeline(&mut *pass, &*pipeline));
        assert!(wpe_webgpu_pass_set_vertex_buffer(
            &mut *pass, 0, &*vertices, 8, 0, false
        ));
        assert!(wpe_webgpu_pass_set_index_buffer(
            &mut *pass, &*indices, 4, 4, 0, false
        ));
        let mut offsets = [0u32];
        assert!(wpe_webgpu_pass_set_bind_group(
            &mut *pass,
            0,
            &*group,
            offsets.as_ptr(),
            1
        ));
        assert!(wpe_webgpu_pass_draw_indexed(&mut *pass, 3, 1, 0, 0, 0));
        assert!(wpe_webgpu_pass_set_scissor(&mut *pass, 2, 0, 2, 2));
        offsets[0] = stride;
        assert!(wpe_webgpu_pass_set_bind_group(
            &mut *pass,
            0,
            &*group,
            offsets.as_ptr(),
            1
        ));
        assert!(wpe_webgpu_pass_draw(&mut *pass, 3, 1, 0, 0));
        assert!(wpe_webgpu_pass_set_bind_group(
            &mut *pass,
            0,
            ptr::null(),
            ptr::null(),
            0
        ));
        drop((uniforms, group, pipeline, vertices, indices));
        assert!(wpe_webgpu_pass_end(&mut *pass, &mut encoder));
    }
    let bytes = read_pixels(&device, &mut encoder, &texture);
    assert_eq!(
        &bytes[..16],
        &[
            255, 0, 0, 255, 255, 0, 0, 255, 0, 255, 0, 255, 0, 255, 0, 255
        ]
    );
}

#[test]
fn invalid_or_abandoned_pass_never_encodes_its_clear() {
    let device = device();
    let texture = texture(&device);
    let view = view(&texture);
    let mut encoder = NativeCommandEncoder::create(&device).unwrap();
    assert!(encoder.clear_color(&view, [1.0, 0.0, 0.0, 1.0]).is_some());
    let mut invalid = begin(&mut encoder, &view, false);
    let pipeline = pipeline(&device, b"red");
    unsafe {
        assert!(wpe_webgpu_pass_set_pipeline(&mut *invalid, &*pipeline));
        assert!(!wpe_webgpu_pass_draw(&mut *invalid, 2, 1, u32::MAX, 0));
        assert!(!wpe_webgpu_pass_set_scissor(&mut *invalid, 0, 0, 1, 1));
        assert!(!wpe_webgpu_pass_end(&mut *invalid, &mut encoder));
    }
    drop(begin(&mut encoder, &view, false));
    let mut wrong = begin(&mut encoder, &view, false);
    let mut other = NativeCommandEncoder::create(&device).unwrap();
    assert!(!unsafe { wpe_webgpu_pass_end(&mut *wrong, &mut other) });
    assert!(!unsafe { wpe_webgpu_pass_end(&mut *wrong, &mut encoder) });
    let bytes = read_pixels(&device, &mut encoder, &texture);
    assert_eq!(&bytes[..4], &[255, 0, 0, 255]);
}

#[test]
fn foreign_resources_and_destroyed_attachment_reject_before_encoding() {
    let foreign = device();
    let device = device();
    let texture = texture(&device);
    let view = view(&texture);
    let mut encoder = NativeCommandEncoder::create(&device).unwrap();
    let foreign_pipeline = pipeline(&foreign, b"red");
    let mut pass = begin(&mut encoder, &view, false);
    unsafe {
        assert!(!wpe_webgpu_pass_set_pipeline(
            &mut *pass,
            &*foreign_pipeline
        ));
        assert!(!wpe_webgpu_pass_end(&mut *pass, &mut encoder));
    }
    let mut destroyed = begin(&mut encoder, &view, false);
    let mut texture = texture;
    unsafe {
        wpe_webgpu_texture_destroy(&mut *texture);
        assert!(!wpe_webgpu_pass_end(&mut *destroyed, &mut encoder));
    }
    assert!(encoder.finish().is_some());
}

#[test]
fn device_loss_consumes_recording_without_encoding() {
    let device = device();
    let texture = texture(&device);
    let view = view(&texture);
    let mut encoder = NativeCommandEncoder::create(&device).unwrap();
    let mut pass = begin(&mut encoder, &view, false);
    device.identity.mark_destroyed();
    unsafe {
        assert!(!wpe_webgpu_pass_set_scissor(&mut *pass, 0, 0, 1, 1));
        assert!(!wpe_webgpu_pass_end(&mut *pass, &mut encoder));
        assert!(wpe_webgpu_pass_create(&mut encoder, &*view, true, 0.0, 0.0, 0.0, 0.0).is_null());
    }
    assert!(encoder.finish().is_none());
}

#[test]
fn draw_without_pipeline_or_index_buffer_is_rejected_before_encoding() {
    let device = device();
    let texture = texture(&device);
    let view = view(&texture);
    let mut encoder = NativeCommandEncoder::create(&device).unwrap();
    let mut missing_pipeline = begin(&mut encoder, &view, false);
    let mut missing_indices = begin(&mut encoder, &view, false);
    let pipeline = pipeline(&device, b"red");
    unsafe {
        assert!(!wpe_webgpu_pass_draw(&mut *missing_pipeline, 3, 1, 0, 0));
        assert!(!wpe_webgpu_pass_end(&mut *missing_pipeline, &mut encoder));
        assert!(wpe_webgpu_pass_set_pipeline(
            &mut *missing_indices,
            &*pipeline
        ));
        assert!(!wpe_webgpu_pass_draw_indexed(
            &mut *missing_indices,
            3,
            1,
            0,
            0,
            0
        ));
        assert!(!wpe_webgpu_pass_end(&mut *missing_indices, &mut encoder));
    }
    assert!(encoder.finish().is_some());
}

#[test]
fn deferred_backend_rejection_prevents_finishing_encoder() {
    let device = device();
    let texture = texture(&device);
    let view = view(&texture);
    let mut encoder = NativeCommandEncoder::create(&device).unwrap();
    let mut pass = begin(&mut encoder, &view, false);
    unsafe {
        assert!(wpe_webgpu_pass_set_scissor(&mut *pass, WIDTH, 0, 1, HEIGHT));
        assert!(wpe_webgpu_pass_end(&mut *pass, &mut encoder));
    }
    assert!(encoder.finish().is_none());
}
