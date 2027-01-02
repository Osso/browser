use super::compute::*;
use super::pass::*;
use super::pipeline::bind_group::*;
use super::pipeline::descriptor::*;
use super::pipeline::layout_entries::*;
use super::pipeline::*;
use super::render::*;
use super::*;
use crate::enums::*;
use crate::guard::last_error;
use crate::sampler::{NativeSamplerDescriptor, wpe_webgpu_sampler_create};
use crate::test_support::*;
use crate::texture::{
    NativeTexture, NativeTextureViewDescriptor, wpe_webgpu_texture_create_view,
    wpe_webgpu_texture_destroy,
};
use crate::upload::wpe_webgpu_queue_write_texture;
use crate::wpe_webgpu_device_mark_destroyed;
use std::ptr;
use wgpu::{BufferUsages, TextureFormat, TextureUsages};

const COLOR: TextureFormat = TextureFormat::Rgba8Unorm;
const SIZE: u32 = 4;
const BLACK: [f64; 4] = [0.0, 0.0, 0.0, 1.0];

fn color_texture(device: &NativeDevice) -> Box<NativeTexture> {
    let usage = TextureUsages::RENDER_ATTACHMENT | TextureUsages::COPY_SRC;
    texture(device, &texture_2d(SIZE, SIZE, COLOR, usage))
}

fn read_target(device: &NativeDevice, target: &NativeTexture) -> Vec<[u8; 4]> {
    read_texels(device, target, [0, 0], [SIZE, SIZE])
}

fn assert_near(actual: [u8; 4], expected: [u8; 4]) {
    let near = actual
        .iter()
        .zip(expected)
        .all(|(actual, expected)| actual.abs_diff(expected) <= 1);
    assert!(near, "{actual:?} is not {expected:?}");
}

/// Instances: red at 0.5, green behind it, blue in front of it but facing away,
/// half-transparent white in front of it, and a black diagonal half in front.
const LAYERS: &str = r#"
struct Layer { @builtin(position) position: vec4f, @location(0) color: vec4f }
@vertex fn vertex(@builtin(vertex_index) index: u32, @builtin(instance_index) layer: u32) -> Layer {
    var corners = array(vec2f(-1, -1), vec2f(3, -1), vec2f(-1, 3));
    if (layer == 2) { corners = array(vec2f(-1, -1), vec2f(-1, 3), vec2f(3, -1)); }
    if (layer == 4) { corners = array(vec2f(-1, -1), vec2f(1, -1), vec2f(-1, 1)); }
    let depths = array(0.5, 0.8, 0.1, 0.3, 0.2);
    let colors = array(vec4f(1, 0, 0, 1), vec4f(0, 1, 0, 1), vec4f(0, 0, 1, 1),
        vec4f(1, 1, 1, 0.5), vec4f(0, 0, 0, 1));
    return Layer(vec4f(corners[index], depths[layer], 1), colors[layer]);
}
@fragment fn fragment(layer: Layer) -> @location(0) vec4f { return layer.color; }
"#;

fn alpha_blended(format: TextureFormat) -> ColorTarget {
    let blend = |source, destination| BlendComponent {
        source: ordinal(BLEND_FACTORS, source),
        destination: ordinal(BLEND_FACTORS, destination),
        operation: ordinal(BLEND_OPERATIONS, wgpu::BlendOperation::Add),
    };
    ColorTarget {
        has_blend: true,
        color: blend(
            wgpu::BlendFactor::SrcAlpha,
            wgpu::BlendFactor::OneMinusSrcAlpha,
        ),
        alpha: blend(wgpu::BlendFactor::One, wgpu::BlendFactor::OneMinusSrcAlpha),
        ..target(format)
    }
}

fn depth_less_equal() -> DepthStencil {
    let keep = ordinal(STENCIL_OPERATIONS, wgpu::StencilOperation::Keep);
    let face = StencilFace {
        compare: ordinal(COMPARE_FUNCTIONS, wgpu::CompareFunction::Always),
        fail_op: keep,
        depth_fail_op: keep,
        pass_op: keep,
    };
    DepthStencil {
        format: format(TextureFormat::Depth24Plus),
        depth_write_enabled: 1,
        depth_compare: ordinal(COMPARE_FUNCTIONS, wgpu::CompareFunction::LessEqual),
        front: face,
        back: face,
        read_mask: u32::MAX,
        write_mask: u32::MAX,
        bias: 0,
        bias_slope_scale: 0.0,
        bias_clamp: 0.0,
    }
}

#[test]
fn depth_culling_and_blending_resolve_from_four_samples() {
    let device = device();
    let module = shader(&device, LAYERS);
    let fragment = stage(&module);
    let targets = [alpha_blended(COLOR)];
    let depth = depth_less_equal();
    let pipeline = pipeline(
        &device,
        &RenderPipelineDescriptor {
            cull_mode: ordinal(CULL_MODES, Some(wgpu::Face::Back)),
            depth_stencil: &depth,
            sample_count: 4,
            ..pipeline_descriptor(&module, &fragment, &targets)
        },
    );
    let multisampled = |format| {
        let mut descriptor = texture_2d(SIZE, SIZE, format, TextureUsages::RENDER_ATTACHMENT);
        descriptor.sample_count = 4;
        view(&texture(&device, &descriptor))
    };
    let (samples, depth_view) = (
        multisampled(COLOR),
        multisampled(TextureFormat::Depth24Plus),
    );
    let output = color_texture(&device);
    let output_view = view(&output);
    let color = ColorAttachment {
        resolve_target: &*output_view,
        ..attachment(&samples, Some(BLACK))
    };
    let depth_attachment = DepthStencilAttachment {
        view: &*depth_view,
        depth_load_op: 1,
        depth_store_op: ordinal(STORE_OPS, wgpu::StoreOp::Discard),
        depth_clear: 1.0,
        stencil_load_op: ABSENT,
        stencil_store_op: ABSENT,
        stencil_clear: 0,
    };
    let mut encoder = encoder(&device);
    let mut pass = begin_pass(&mut encoder, &color, &depth_attachment);
    unsafe {
        assert!(wpe_webgpu_render_set_pipeline(&mut *pass, &*pipeline));
        assert!(wpe_webgpu_render_draw(&mut *pass, 3, 5, 0, 0));
        assert!(wpe_webgpu_render_pass_end(&mut *pass));
    }
    assert!(submit(&device, &mut finish(&mut encoder)));
    let texels = read_target(&device, &output);
    let texel = |x: u32, y: u32| texels[(y * SIZE + x) as usize];
    // White at one half over red. Green, blue and the cleared depth do not show.
    assert_near(texel(3, 0), [255, 128, 128, 255]);
    assert_near(texel(0, 3), [0, 0, 0, 255]);
    // The edge of the black half crosses this texel, so only some samples are black.
    let edge = texel(1, 1)[0];
    assert!(
        (32..224).contains(&edge),
        "the edge has no coverage: {edge}"
    );
}

const COMPUTE: &str = r#"
override green: f32;
@group(0) @binding(0) var<storage, read_write> output: array<vec4f>;
@compute @workgroup_size(1) fn main(@builtin(global_invocation_id) id: vec3u) {
    output[id.x] = vec4f(0, green, 0, f32(id.x));
}
"#;

const CUBE: &str = r#"
@group(0) @binding(0) var faces: texture_cube<f32>;
@group(0) @binding(1) var linear: sampler;
@group(0) @binding(2) var<storage, read> computed: array<vec4f>;
@vertex fn vertex(@builtin(vertex_index) index: u32) -> @builtin(position) vec4f {
    return vec4f(f32(index & 1) * 4 - 1, f32(index >> 1) * 4 - 1, 0, 1);
}
@fragment fn fragment() -> @location(0) vec4f {
    return textureSampleLevel(faces, linear, vec3f(-1, 0, 0), 1) + computed[1];
}
"#;

/// Six faces with two levels. Only level one of the -x face is blue.
fn cube_texture(device: &NativeDevice) -> Box<NativeTexture> {
    let usage = TextureUsages::TEXTURE_BINDING | TextureUsages::COPY_DST;
    let mut descriptor = texture_2d(4, 4, COLOR, usage);
    descriptor.size.depth_or_array_layers = 6;
    descriptor.mip_level_count = 2;
    let texture = texture(device, &descriptor);
    for (layer, level) in (0..6).flat_map(|layer| [(layer, 0), (layer, 1)]) {
        let size = 4 >> level;
        let blue = u8::from((layer, level) == (1, 1)) * 255;
        let texels = [255 - blue, 0, blue, 0].repeat((size * size) as usize);
        let copy = TextureCopy {
            texture: &*texture,
            mip_level: level,
            x: 0,
            y: 0,
            z: layer,
            aspect: 0,
        };
        let layout = BufferLayout {
            offset: 0,
            bytes_per_row: size * 4,
            rows_per_image: ABSENT,
        };
        let extent = Extent {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        };
        let (data, length) = (texels.as_ptr(), texels.len());
        assert!(unsafe {
            wpe_webgpu_queue_write_texture(device, &copy, data, length, &layout, &extent)
        });
    }
    texture
}

fn linear_sampler(device: &NativeDevice) -> Box<crate::sampler::NativeSampler> {
    let clamp = ordinal(ADDRESS_MODES, wgpu::AddressMode::ClampToEdge);
    let linear = ordinal(FILTER_MODES, wgpu::FilterMode::Linear);
    owned(unsafe {
        wpe_webgpu_sampler_create(
            device,
            &NativeSamplerDescriptor {
                address_mode_u: clamp,
                address_mode_v: clamp,
                address_mode_w: clamp,
                mag_filter: linear,
                min_filter: linear,
                mipmap_filter: ordinal(MIPMAP_FILTER_MODES, wgpu::MipmapFilterMode::Linear),
                lod_min_clamp: 0.0,
                lod_max_clamp: 32.0,
                compare: ABSENT,
                max_anisotropy: 4,
            },
        )
    })
}

const EMPTY_ENTRY: BindGroupEntry = BindGroupEntry {
    binding: 0,
    buffer: ptr::null(),
    offset: 0,
    size: 0,
    has_size: false,
    texture_view: ptr::null(),
    sampler: ptr::null(),
};

fn group(
    device: &NativeDevice,
    layout: *mut NativeBindGroupLayout,
    entries: &[BindGroupEntry],
) -> Box<NativeBindGroup> {
    let layout = owned(layout);
    owned(unsafe {
        wpe_webgpu_bind_group_create(device, &*layout, entries.as_ptr(), entries.len())
    })
}

fn dispatch(device: &NativeDevice, encoder: &mut NativeCommandEncoder, output: &NativeBuffer) {
    let module = shader(device, COMPUTE);
    let green = Constant {
        name: Text {
            data: b"green".as_ptr(),
            length: 5,
        },
        value: 1.0,
    };
    let stage = StageDescriptor {
        constants: &green,
        constant_count: 1,
        ..stage(&module)
    };
    unsafe {
        let pipeline = owned(wpe_webgpu_compute_pipeline_create(
            device,
            ptr::null(),
            &stage,
        ));
        let layout = wpe_webgpu_compute_pipeline_get_bind_group_layout(device, &*pipeline, 0);
        let entry = BindGroupEntry {
            buffer: output,
            ..EMPTY_ENTRY
        };
        let group = group(device, layout, &[entry]);
        let mut pass = owned(wpe_webgpu_compute_pass_begin(encoder));
        assert!(wpe_webgpu_compute_pass_set_pipeline(&mut *pass, &*pipeline));
        assert!(wpe_webgpu_compute_pass_set_bind_group(
            &mut *pass,
            0,
            &*group,
            ptr::null(),
            0
        ));
        assert!(wpe_webgpu_compute_pass_dispatch(&mut *pass, 2, 1, 1));
        assert!(wpe_webgpu_compute_pass_end(&mut *pass));
    }
}

#[test]
fn bundle_draws_a_cube_texture_and_a_computed_buffer() {
    let device = device();
    let mut encoder = encoder(&device);
    let computed = buffer(&device, 32, BufferUsages::STORAGE);
    dispatch(&device, &mut encoder, &computed);

    let module = shader(&device, CUBE);
    let fragment = stage(&module);
    let targets = [target(COLOR)];
    let descriptor = pipeline_descriptor(&module, &fragment, &targets);
    let pipeline = pipeline(&device, &descriptor);
    let cube = cube_texture(&device);
    let cube_view = owned(unsafe {
        wpe_webgpu_texture_create_view(
            &*cube,
            &NativeTextureViewDescriptor {
                dimension: ordinal(VIEW_DIMENSIONS, wgpu::TextureViewDimension::Cube),
                ..DEFAULT_VIEW
            },
        )
    });
    let sampler = linear_sampler(&device);
    let entries = [
        BindGroupEntry {
            texture_view: &*cube_view,
            ..EMPTY_ENTRY
        },
        BindGroupEntry {
            binding: 1,
            sampler: &*sampler,
            ..EMPTY_ENTRY
        },
        BindGroupEntry {
            binding: 2,
            buffer: &*computed,
            ..EMPTY_ENTRY
        },
    ];
    let layout =
        unsafe { wpe_webgpu_render_pipeline_get_bind_group_layout(&device, &*pipeline, 0) };
    let group = group(&device, layout, &entries);
    let formats = [format(COLOR)];
    let bundle = unsafe {
        let mut recorder = owned(wpe_webgpu_render_bundle_recorder_create(
            &device,
            &RenderBundleDescriptor {
                color_formats: formats.as_ptr(),
                color_format_count: 1,
                depth_stencil_format: ABSENT,
                depth_read_only: false,
                stencil_read_only: false,
                sample_count: 1,
            },
        ));
        assert!(wpe_webgpu_render_set_pipeline(&mut *recorder, &*pipeline));
        assert!(wpe_webgpu_render_set_bind_group(
            &mut *recorder,
            0,
            &*group,
            ptr::null(),
            0
        ));
        assert!(wpe_webgpu_render_draw(&mut *recorder, 3, 1, 0, 0));
        owned(wpe_webgpu_render_recorder_finish_bundle(
            &mut *recorder,
            &device,
        ))
    };
    // The bundle keeps its resources alive.
    drop((pipeline, group, cube_view, cube, sampler, computed));
    let output = color_texture(&device);
    let output_view = view(&output);
    let mut pass = begin_pass(
        &mut encoder,
        &attachment(&output_view, Some(BLACK)),
        ptr::null(),
    );
    unsafe {
        let bundles = [ptr::from_ref(&*bundle)];
        assert!(wpe_webgpu_render_pass_execute_bundles(
            &mut *pass,
            bundles.as_ptr(),
            1
        ));
        assert!(wpe_webgpu_render_pass_end(&mut *pass));
    }
    assert!(submit(&device, &mut finish(&mut encoder)));
    assert_eq!(read_target(&device, &output), [[0, 255, 255, 255]; 16]);
}

const QUADS: &str = r#"
@group(0) @binding(0) var<uniform> color: vec4f;
@vertex fn vertex(@location(0) corner: vec2f, @location(1) shift: vec3f) -> @builtin(position) vec4f {
    return vec4f(corner + shift.xy, shift.z, 1);
}
@fragment fn fragment() -> @location(0) vec4f { return color; }
"#;

fn dynamic_uniform_layout(device: &NativeDevice) -> Box<NativeBindGroupLayout> {
    let uniform = wgpu::BufferBindingType::Uniform;
    let entry = BindGroupLayoutEntry {
        binding: 0,
        visibility: wgpu::ShaderStages::FRAGMENT.bits(),
        kind: BUFFER,
        kind_type: ordinal(BUFFER_TYPES, uniform),
        format: ABSENT,
        view_dimension: ABSENT,
        multisampled: false,
        has_dynamic_offset: true,
        min_binding_size: 16,
    };
    owned(unsafe { wpe_webgpu_bind_group_layout_create(device, &entry, 1) })
}

fn quad_pipeline(
    device: &NativeDevice,
    layout: &NativeBindGroupLayout,
) -> Box<NativeRenderPipeline> {
    let module = shader(device, QUADS);
    let groups = [ptr::from_ref(layout)];
    let layout = owned(unsafe { wpe_webgpu_pipeline_layout_create(device, groups.as_ptr(), 1) });
    let attribute = |format, shader_location| VertexAttribute {
        format: ordinal(VERTEX_FORMATS, format),
        offset: 0,
        shader_location,
    };
    let corner = attribute(wgpu::VertexFormat::Float32x2, 0);
    let shift = attribute(wgpu::VertexFormat::Float32x3, 1);
    let vertex_buffer = |array_stride, step_mode, attributes| VertexBuffer {
        array_stride,
        step_mode: ordinal(STEP_MODES, step_mode),
        attributes,
        attribute_count: 1,
    };
    let buffers = [
        vertex_buffer(8, wgpu::VertexStepMode::Vertex, &corner),
        vertex_buffer(12, wgpu::VertexStepMode::Instance, &shift),
    ];
    let fragment = stage(&module);
    let targets = [target(COLOR)];
    pipeline(
        device,
        &RenderPipelineDescriptor {
            layout: &*layout,
            buffers: buffers.as_ptr(),
            buffer_count: buffers.len(),
            topology: ordinal(TOPOLOGIES, wgpu::PrimitiveTopology::TriangleStrip),
            strip_index_format: ordinal(INDEX_FORMATS, wgpu::IndexFormat::Uint16),
            ..pipeline_descriptor(&module, &fragment, &targets)
        },
    )
}

#[test]
fn indexed_instances_use_offsets_viewport_scissor_and_a_loaded_target() {
    let device = device();
    let layout = dynamic_uniform_layout(&device);
    let pipeline = quad_pipeline(&device, &layout);
    let mut colors = floats(&[1.0, 0.0, 0.0, 1.0]);
    colors.resize(256, 0);
    colors.extend(floats(&[0.0, 1.0, 0.0, 1.0]));
    let uniforms = upload(&device, &colors, BufferUsages::UNIFORM);
    let entry = BindGroupEntry {
        buffer: &*uniforms,
        size: 16,
        has_size: true,
        ..EMPTY_ENTRY
    };
    let group = owned(unsafe { wpe_webgpu_bind_group_create(&device, &*layout, &entry, 1) });
    // A quad of the left half after an unused vertex, moved right by instance one.
    let corners = floats(&[9.0, 9.0, -1.0, -1.0, 0.0, -1.0, -1.0, 1.0, 0.0, 1.0]);
    let corners = upload(&device, &corners, BufferUsages::VERTEX);
    let shifts = upload(
        &device,
        &floats(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0]),
        BufferUsages::VERTEX,
    );
    let indices: Vec<u8> = [7u16, 7, 7, 1, 2, 3, 4, 7]
        .into_iter()
        .flat_map(u16::to_le_bytes)
        .collect();
    let indices = upload(&device, &indices, BufferUsages::INDEX);
    let output = color_texture(&device);
    let output_view = view(&output);
    let uint16 = ordinal(INDEX_FORMATS, wgpu::IndexFormat::Uint16);
    for (clear, offset, instance) in [(Some(BLACK), 0u32, 0), (None, 256, 1)] {
        let mut encoder = encoder(&device);
        let mut pass = begin_pass(&mut encoder, &attachment(&output_view, clear), ptr::null());
        unsafe {
            let pass = &mut *pass;
            assert!(wpe_webgpu_render_set_pipeline(pass, &*pipeline));
            assert!(wpe_webgpu_render_set_bind_group(
                pass, 0, &*group, &offset, 1
            ));
            assert!(wpe_webgpu_render_set_vertex_buffer(
                pass, 0, &*corners, 8, 0, false
            ));
            assert!(wpe_webgpu_render_set_vertex_buffer(
                pass, 1, &*shifts, 0, 24, true
            ));
            assert!(wpe_webgpu_render_set_index_buffer(
                pass, &*indices, uint16, 4, 12, true
            ));
            assert!(wpe_webgpu_render_pass_set_viewport(
                pass, 0.0, 0.0, 4.0, 2.0, 0.0, 1.0
            ));
            assert!(wpe_webgpu_render_pass_set_scissor(pass, 1, 0, 3, 4));
            assert!(wpe_webgpu_render_draw_indexed(pass, 4, 1, 1, -1, instance));
            assert!(wpe_webgpu_render_pass_end(pass));
            assert!(!wpe_webgpu_render_pass_end(pass));
        }
        assert!(submit(&device, &mut finish(&mut encoder)));
    }
    let (black, red, green) = ([0, 0, 0, 255], [255, 0, 0, 255], [0, 255, 0, 255]);
    let drawn = [black, red, green, green];
    let expected = [drawn, drawn, [black; 4], [black; 4]].concat();
    assert_eq!(read_target(&device, &output), expected);
}

#[test]
fn occlusion_queries_count_only_visible_draws() {
    let device = device();
    let module = shader(&device, LAYERS);
    let fragment = stage(&module);
    let targets = [target(COLOR)];
    let pipeline = pipeline(
        &device,
        &RenderPipelineDescriptor {
            cull_mode: ordinal(CULL_MODES, Some(wgpu::Face::Back)),
            ..pipeline_descriptor(&module, &fragment, &targets)
        },
    );
    let queries = owned(unsafe { wpe_webgpu_occlusion_query_set_create(&device, 2) });
    let output = color_texture(&device);
    let output_view = view(&output);
    let color = attachment(&output_view, Some(BLACK));
    let results = buffer(
        &device,
        16,
        BufferUsages::QUERY_RESOLVE | BufferUsages::COPY_SRC,
    );
    let mut encoder = encoder(&device);
    unsafe {
        let mut pass = owned(wpe_webgpu_render_pass_begin(
            &mut *encoder,
            &RenderPassDescriptor {
                colors: &color,
                color_count: 1,
                depth_stencil: ptr::null(),
                occlusion_queries: &*queries,
            },
        ));
        assert!(wpe_webgpu_render_set_pipeline(&mut *pass, &*pipeline));
        // Instance zero is visible. Instance two faces away.
        for (query, instance) in [(0, 0), (1, 2)] {
            assert!(wpe_webgpu_render_pass_begin_occlusion_query(
                &mut *pass, query
            ));
            assert!(wpe_webgpu_render_draw(&mut *pass, 3, 1, 0, instance));
            assert!(wpe_webgpu_render_pass_end_occlusion_query(&mut *pass));
        }
        assert!(wpe_webgpu_render_pass_end(&mut *pass));
        assert!(wpe_webgpu_command_encoder_resolve_query_set(
            &mut *encoder,
            &*queries,
            0,
            2,
            &*results,
            0
        ));
    }
    assert!(submit(&device, &mut finish(&mut encoder)));
    let counts = read_buffer(&device, &results, 16);
    assert_ne!(counts[..8], [0; 8]);
    assert_eq!(counts[8..], [0; 8]);
}

#[test]
fn rejected_calls_report_the_reason_from_wgpu() {
    let mut device = device();
    let module = shader(&device, LAYERS);
    let fragment = stage(&module);
    let mismatch = [target(TextureFormat::Rgba8Uint)];
    let descriptor = pipeline_descriptor(&module, &fragment, &mismatch);
    assert!(unsafe { wpe_webgpu_render_pipeline_create(&device, &descriptor) }.is_null());
    let message = last_error().expect("pipeline error");
    assert!(message.contains("Color state [0] is invalid"), "{message}");

    let source = "@compute @workgroup_size(1) fn main() { missing(); }";
    let handle = unsafe {
        crate::shader::wpe_webgpu_shader_module_create(&device, source.as_ptr(), source.len())
    };
    assert!(handle.is_null());
    let message = last_error().expect("shader error");
    assert!(message.contains("missing"), "{message}");

    // wgpu reports a bad pass command when the encoder is finished.
    let output = color_texture(&device);
    let output_view = view(&output);
    let mut bad_encoder = encoder(&device);
    let color = attachment(&output_view, Some(BLACK));
    let mut pass = begin_pass(&mut bad_encoder, &color, ptr::null());
    assert!(unsafe { wpe_webgpu_render_draw(&mut *pass, 3, 1, 0, 0) });
    unsafe { wpe_webgpu_render_pass_end(&mut *pass) };
    assert!(unsafe { wpe_webgpu_command_encoder_finish(&mut *bad_encoder) }.is_null());
    let message = last_error().expect("draw error");
    assert!(message.contains("pipeline"), "{message}");

    // A lost device gives no reason: the page learns it from `device.lost`.
    unsafe { wpe_webgpu_device_mark_destroyed(&mut device) };
    assert!(unsafe { wpe_webgpu_command_encoder_create(&device) }.is_null());
    assert_eq!(last_error(), None);
}

#[test]
fn foreign_and_destroyed_attachments_are_rejected() {
    let (device, foreign) = (device(), device());
    let output = color_texture(&foreign);
    let output_view = view(&output);
    let color = attachment(&output_view, Some(BLACK));
    let descriptor = RenderPassDescriptor {
        colors: &color,
        color_count: 1,
        depth_stencil: ptr::null(),
        occlusion_queries: ptr::null(),
    };
    let mut wrong = encoder(&device);
    assert!(unsafe { wpe_webgpu_render_pass_begin(&mut *wrong, &descriptor) }.is_null());
    assert!(last_error().is_some());

    let mut output = output;
    let mut late = encoder(&foreign);
    let mut pass = begin_pass(&mut late, &color, ptr::null());
    assert!(unsafe { wpe_webgpu_render_pass_end(&mut *pass) });
    let mut commands = finish(&mut late);
    unsafe { wpe_webgpu_texture_destroy(&mut *output) };
    assert!(!submit(&foreign, &mut commands));
    assert!(last_error().is_some());
}
