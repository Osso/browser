use std::mem::size_of;

const FLOAT32: u32 = 1;
const FLOAT32X2: u32 = 2;
const FLOAT32X4: u32 = 3;
const UINT32: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VertexAttributeInput {
    pub format: u32,
    pub offset: u64,
    pub shader_location: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VertexBufferInput {
    pub array_stride: u64,
    pub per_instance: bool,
    pub attributes: *const VertexAttributeInput,
    pub attribute_count: usize,
}

pub(super) struct ResolvedBuffer {
    stride: u64,
    step_mode: wgpu::VertexStepMode,
    attributes: Vec<wgpu::VertexAttribute>,
}

impl ResolvedBuffer {
    pub(super) fn layout(&self) -> wgpu::VertexBufferLayout<'_> {
        wgpu::VertexBufferLayout {
            array_stride: self.stride,
            step_mode: self.step_mode,
            attributes: &self.attributes,
        }
    }
}

impl VertexAttributeInput {
    fn resolve(&self, limits: &wgpu::Limits) -> Option<wgpu::VertexAttribute> {
        let format = match self.format {
            FLOAT32 => wgpu::VertexFormat::Float32,
            FLOAT32X2 => wgpu::VertexFormat::Float32x2,
            FLOAT32X4 => wgpu::VertexFormat::Float32x4,
            UINT32 => wgpu::VertexFormat::Uint32,
            _ => return None,
        };
        if self.shader_location >= limits.max_vertex_attributes {
            return None;
        }
        let end = self.offset.checked_add(format.size())?;
        if end > u64::from(limits.max_vertex_buffer_array_stride) {
            return None;
        }
        Some(wgpu::VertexAttribute {
            format,
            offset: self.offset,
            shader_location: self.shader_location,
        })
    }
}

// Callers guarantee storage for each accepted span and valid C struct values.
unsafe fn bounded_span<'a, T>(pointer: *const T, count: usize, limit: usize) -> Option<&'a [T]> {
    if count > limit || count > isize::MAX as usize / size_of::<T>() {
        return None;
    }
    if count == 0 {
        return Some(&[]);
    }
    if pointer.is_null() || !pointer.is_aligned() {
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts(pointer, count) })
}

impl VertexBufferInput {
    unsafe fn resolve(&self, limits: &wgpu::Limits, remaining: usize) -> Option<ResolvedBuffer> {
        if self.array_stride > u64::from(limits.max_vertex_buffer_array_stride) {
            return None;
        }
        let attributes = unsafe { bounded_span(self.attributes, self.attribute_count, remaining) }?;
        let attributes = attributes
            .iter()
            .map(|attribute| attribute.resolve(limits))
            .collect::<Option<Vec<_>>>()?;
        let step_mode = if self.per_instance {
            wgpu::VertexStepMode::Instance
        } else {
            wgpu::VertexStepMode::Vertex
        };
        Some(ResolvedBuffer {
            stride: self.array_stride,
            step_mode,
            attributes,
        })
    }
}

pub(super) unsafe fn resolve_buffers(
    limits: &wgpu::Limits,
    buffers: *const VertexBufferInput,
    count: usize,
) -> Option<Vec<ResolvedBuffer>> {
    let buffers = unsafe { bounded_span(buffers, count, limits.max_vertex_buffers as usize) }?;
    let mut remaining = limits.max_vertex_attributes as usize;
    buffers
        .iter()
        .map(|buffer| {
            let resolved = unsafe { buffer.resolve(limits, remaining) }?;
            remaining -= resolved.attributes.len();
            Some(resolved)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::pipeline::{
        NativeRenderPipeline, wpe_webgpu_render_pipeline_create_with_inputs,
    };
    use crate::shader::{NativeShaderModule, wpe_webgpu_shader_module_create};
    use crate::texture::FORMAT_RGBA8_UNORM_SRGB;
    use crate::{NativeDevice, POWER_HIGH, discover_hardware_adapter};
    use std::ptr;
    use wgpu::util::DeviceExt;

    const SHADER: &str = "
        struct Out {
            @builtin(position) position: vec4<f32>,
            @location(0) color: vec4<f32>,
        };
        @vertex fn vs(@location(0) pos: vec2<f32>, @location(1) scale: f32,
                      @location(2) shift: vec2<f32>, @location(3) tint: vec4<f32>,
                      @location(4) mask: u32) -> Out {
            var out: Out;
            out.position = vec4<f32>(pos * scale + shift, 0.0, 1.0);
            out.color = tint * f32(mask);
            return out;
        }
        @fragment fn fs(in: Out) -> @location(0) vec4<f32> { return in.color; }
    ";

    const VERTEX: [VertexAttributeInput; 2] =
        [attribute(FLOAT32X2, 0, 0), attribute(FLOAT32, 8, 1)];
    const INSTANCE: [VertexAttributeInput; 3] = [
        attribute(FLOAT32X2, 0, 2),
        attribute(FLOAT32X4, 8, 3),
        attribute(UINT32, 24, 4),
    ];

    const fn attribute(format: u32, offset: u64, shader_location: u32) -> VertexAttributeInput {
        VertexAttributeInput {
            format,
            offset,
            shader_location,
        }
    }

    fn layout(
        attributes: &[VertexAttributeInput],
        array_stride: u64,
        per_instance: bool,
    ) -> VertexBufferInput {
        VertexBufferInput {
            array_stride,
            per_instance,
            attributes: attributes.as_ptr(),
            attribute_count: attributes.len(),
        }
    }

    fn hardware_device() -> NativeDevice {
        let adapter =
            discover_hardware_adapter(POWER_HIGH).expect("physical Vulkan adapter unavailable");
        let device = NativeDevice::request(&adapter).expect("could not request Vulkan device");
        println!(
            "Vertex pipeline test GPU: {}",
            device.device.adapter_info().name
        );
        device
    }

    fn shader(device: &NativeDevice) -> Box<NativeShaderModule> {
        let shader =
            unsafe { wpe_webgpu_shader_module_create(device, SHADER.as_ptr(), SHADER.len()) };
        assert!(!shader.is_null());
        unsafe { Box::from_raw(shader) }
    }

    unsafe fn create(
        device: &NativeDevice,
        shader: &NativeShaderModule,
        inputs: *const VertexBufferInput,
        count: usize,
        blend: bool,
    ) -> Option<Box<NativeRenderPipeline>> {
        let pipeline = unsafe {
            wpe_webgpu_render_pipeline_create_with_inputs(
                device,
                shader,
                ptr::null(),
                0,
                shader,
                ptr::null(),
                0,
                FORMAT_RGBA8_UNORM_SRGB,
                ptr::null(),
                inputs,
                count,
                blend,
            )
        };
        (!pipeline.is_null()).then(|| unsafe { Box::from_raw(pipeline) })
    }

    fn vertex_buffer(device: &wgpu::Device, words: &[u32]) -> wgpu::Buffer {
        let bytes: Vec<_> = words.iter().flat_map(|word| word.to_ne_bytes()).collect();
        device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: &bytes,
            usage: wgpu::BufferUsages::VERTEX,
        })
    }

    fn draw_pixel(device: &NativeDevice, pipeline: &NativeRenderPipeline) -> [u8; 4] {
        let gpu = &device.device;
        let vertices = [-1.0f32, -1.0, 1.0, 3.0, -1.0, 1.0, -1.0, 3.0, 1.0];
        let vertex = vertex_buffer(gpu, &vertices.map(f32::to_bits));
        // First instance is offscreen; the second uses the full-screen triangle.
        let first = [10.0f32, 10.0, 0.0, 0.0, 0.0, 1.0].map(f32::to_bits);
        let second = [0.0f32, 0.0, 0.25, 0.0, 0.0, 0.5].map(f32::to_bits);
        let instances: Vec<_> = first
            .into_iter()
            .chain([1])
            .chain(second)
            .chain([1])
            .collect();
        let instance = vertex_buffer(gpu, &instances);
        let texture = gpu.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let readback = gpu.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 4, // One RGBA8 pixel.
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color {
                            r: 0.0,
                            g: 0.5,
                            b: 1.0,
                            a: 0.5,
                        }),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            pass.set_pipeline(&pipeline.pipeline);
            pass.set_vertex_buffer(0, vertex.slice(..));
            pass.set_vertex_buffer(1, instance.slice(..));
            pass.draw(0..3, 0..2);
        }
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: None,
                    rows_per_image: None,
                },
            },
            texture.size(),
        );
        submit_and_read_pixel(device, encoder, &readback)
    }

    fn submit_and_read_pixel(
        device: &NativeDevice,
        encoder: wgpu::CommandEncoder,
        readback: &wgpu::Buffer,
    ) -> [u8; 4] {
        device.queue.submit([encoder.finish()]);
        let slice = readback.slice(..);
        let (send, receive) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            send.send(result).unwrap()
        });
        device
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        receive.recv().unwrap().unwrap();
        let bytes = slice.get_mapped_range().unwrap();
        bytes[..4].try_into().unwrap()
    }

    #[test]
    fn vertex_inputs_render_instances_and_premultiplied_blend() {
        let device = hardware_device();
        let shader = shader(&device);
        let inputs = [layout(&VERTEX, 12, false), layout(&INSTANCE, 28, true)];
        // Linear RGB result is (0.25, 0.25, 0.5) with blending; readback is sRGB.
        for (blend, expected) in [(true, [137u8, 137, 188, 191]), (false, [137, 0, 0, 128])] {
            let pipeline =
                unsafe { create(&device, &shader, inputs.as_ptr(), inputs.len(), blend) }
                    .expect("input pipeline");
            let pixel = draw_pixel(&device, &pipeline);
            println!("blend={blend}: {pixel:?}");
            assert!(
                pixel
                    .iter()
                    .zip(expected)
                    .all(|(actual, expected)| actual.abs_diff(expected) <= 1)
            );
        }
    }

    #[test]
    fn vertex_inputs_reject_invalid_spans_and_wgpu_descriptors() {
        let device = hardware_device();
        let shader = shader(&device);
        let inputs = [layout(&VERTEX, 12, false), layout(&INSTANCE, 28, true)];
        let limits = device.device.limits();
        for (pointer, count) in [
            (ptr::null(), 1),
            (inputs.as_ptr(), usize::MAX),
            (inputs.as_ptr(), limits.max_vertex_buffers as usize + 1),
        ] {
            assert!(unsafe { create(&device, &shader, pointer, count, true) }.is_none());
        }
        let invalid_format = [attribute(u32::MAX, 0, 0)];
        let invalid_offset = [attribute(FLOAT32X2, u64::MAX, 0)];
        let invalid_location = [attribute(FLOAT32X2, 0, limits.max_vertex_attributes)];
        let unaligned_offset = [attribute(FLOAT32X2, 1, 0)];
        let duplicate = [attribute(FLOAT32X2, 0, 0), attribute(FLOAT32, 8, 0)];
        let wrong_shader_type = [attribute(UINT32, 0, 0), VERTEX[1]];
        let invalid = [
            VertexBufferInput {
                attributes: ptr::null(),
                ..inputs[0]
            },
            VertexBufferInput {
                attribute_count: usize::MAX,
                ..inputs[0]
            },
            VertexBufferInput {
                attribute_count: limits.max_vertex_attributes as usize + 1,
                ..inputs[0]
            },
            layout(
                &VERTEX,
                u64::from(limits.max_vertex_buffer_array_stride) + 4,
                false,
            ),
            layout(&invalid_format, 12, false),
            layout(&invalid_offset, 12, false),
            layout(&invalid_location, 12, false),
            layout(&unaligned_offset, 12, false),
            layout(&VERTEX, 8, false),
            layout(&VERTEX, 13, false),
            layout(&duplicate, 12, false),
            layout(&wrong_shader_type, 12, false),
        ];
        for input in invalid {
            let pair = [input, inputs[1]];
            assert!(unsafe { create(&device, &shader, pair.as_ptr(), pair.len(), true) }.is_none());
        }
        assert!(
            unsafe { create(&device, &shader, ptr::null(), 0, false) }.is_none(),
            "missing shader inputs"
        );
    }
}
