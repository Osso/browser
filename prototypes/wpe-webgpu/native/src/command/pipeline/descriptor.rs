//! Conversion of the C render pipeline descriptor. wgpu validates the result.

use super::{NativePipelineLayout, pipeline_layout};
use crate::DeviceIdentity;
use crate::enums::{
    ABSENT, BLEND_FACTORS, BLEND_OPERATIONS, COMPARE_FUNCTIONS, CULL_MODES, FRONT_FACES,
    INDEX_FORMATS, STENCIL_OPERATIONS, STEP_MODES, TEXTURE_FORMATS, TOPOLOGIES, VERTEX_FORMATS,
    decode, decode_optional,
};
use crate::guard::{reject, span};
use crate::shader::NativeShaderModule;

/// UTF-8 text. Null data means that the text is absent.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Text {
    pub data: *const u8,
    pub length: usize,
}

impl Text {
    unsafe fn resolve<'a>(&self) -> Option<Option<&'a str>> {
        if self.data.is_null() {
            return Some(None);
        }
        match std::str::from_utf8(unsafe { span(self.data, self.length) }?) {
            Ok(text) => Some(Some(text)),
            Err(_) => reject("A name is not valid UTF-8."),
        }
    }
}

#[repr(C)]
pub struct Constant {
    pub name: Text,
    pub value: f64,
}

#[repr(C)]
pub struct StageDescriptor {
    pub module: *const NativeShaderModule,
    pub entry_point: Text,
    pub constants: *const Constant,
    pub constant_count: usize,
}

pub(super) struct Stage<'a> {
    pub(super) module: &'a wgpu::ShaderModule,
    pub(super) entry: Option<&'a str>,
    constants: Vec<(&'a str, f64)>,
}

impl StageDescriptor {
    pub(super) unsafe fn resolve<'a>(&self, identity: &DeviceIdentity) -> Option<Stage<'a>> {
        let constants = unsafe { span(self.constants, self.constant_count) }?
            .iter()
            .map(|constant| {
                let name = unsafe { constant.name.resolve() }?;
                Some((name.unwrap_or_default(), constant.value))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Stage {
            module: unsafe { self.module.as_ref() }?.for_device(identity)?,
            entry: unsafe { self.entry_point.resolve() }?,
            constants,
        })
    }
}

impl Stage<'_> {
    pub(super) fn options(&self) -> wgpu::PipelineCompilationOptions<'_> {
        wgpu::PipelineCompilationOptions {
            constants: &self.constants,
            ..Default::default()
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VertexAttribute {
    pub format: u32,
    pub offset: u64,
    pub shader_location: u32,
}

/// An absent step mode is an empty slot.
#[repr(C)]
pub struct VertexBuffer {
    pub array_stride: u64,
    pub step_mode: u32,
    pub attributes: *const VertexAttribute,
    pub attribute_count: usize,
}

struct ResolvedBuffer {
    stride: u64,
    step_mode: Option<wgpu::VertexStepMode>,
    attributes: Vec<wgpu::VertexAttribute>,
}

impl VertexBuffer {
    unsafe fn resolve(&self) -> Option<ResolvedBuffer> {
        let attributes = unsafe { span(self.attributes, self.attribute_count) }?
            .iter()
            .map(|attribute| {
                Some(wgpu::VertexAttribute {
                    format: decode(VERTEX_FORMATS, attribute.format)?,
                    offset: attribute.offset,
                    shader_location: attribute.shader_location,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(ResolvedBuffer {
            stride: self.array_stride,
            step_mode: decode_optional(STEP_MODES, self.step_mode)?,
            attributes,
        })
    }
}

impl ResolvedBuffer {
    fn layout(&self) -> Option<wgpu::VertexBufferLayout<'_>> {
        Some(wgpu::VertexBufferLayout {
            array_stride: self.stride,
            step_mode: self.step_mode?,
            attributes: &self.attributes,
        })
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct BlendComponent {
    pub source: u32,
    pub destination: u32,
    pub operation: u32,
}

impl BlendComponent {
    fn resolve(&self) -> Option<wgpu::BlendComponent> {
        Some(wgpu::BlendComponent {
            src_factor: decode(BLEND_FACTORS, self.source)?,
            dst_factor: decode(BLEND_FACTORS, self.destination)?,
            operation: decode(BLEND_OPERATIONS, self.operation)?,
        })
    }
}

/// An absent format is an empty slot.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ColorTarget {
    pub format: u32,
    pub has_blend: bool,
    pub color: BlendComponent,
    pub alpha: BlendComponent,
    pub write_mask: u32,
}

impl ColorTarget {
    fn resolve(&self) -> Option<Option<wgpu::ColorTargetState>> {
        if self.format == ABSENT {
            return Some(None);
        }
        let Some(write_mask) = wgpu::ColorWrites::from_bits(self.write_mask) else {
            return reject("The color target write mask is invalid.");
        };
        let blend = if self.has_blend {
            Some(wgpu::BlendState {
                color: self.color.resolve()?,
                alpha: self.alpha.resolve()?,
            })
        } else {
            None
        };
        Some(Some(wgpu::ColorTargetState {
            format: decode(TEXTURE_FORMATS, self.format)?,
            blend,
            write_mask,
        }))
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct StencilFace {
    pub compare: u32,
    pub fail_op: u32,
    pub depth_fail_op: u32,
    pub pass_op: u32,
}

impl StencilFace {
    fn resolve(&self) -> Option<wgpu::StencilFaceState> {
        Some(wgpu::StencilFaceState {
            compare: decode(COMPARE_FUNCTIONS, self.compare)?,
            fail_op: decode(STENCIL_OPERATIONS, self.fail_op)?,
            depth_fail_op: decode(STENCIL_OPERATIONS, self.depth_fail_op)?,
            pass_op: decode(STENCIL_OPERATIONS, self.pass_op)?,
        })
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DepthStencil {
    pub format: u32,
    pub depth_write_enabled: u32,
    pub depth_compare: u32,
    pub front: StencilFace,
    pub back: StencilFace,
    pub read_mask: u32,
    pub write_mask: u32,
    pub bias: i32,
    pub bias_slope_scale: f32,
    pub bias_clamp: f32,
}

impl DepthStencil {
    fn resolve(&self) -> Option<wgpu::DepthStencilState> {
        Some(wgpu::DepthStencilState {
            format: decode(TEXTURE_FORMATS, self.format)?,
            depth_write_enabled: decode_optional(&[false, true], self.depth_write_enabled)?,
            depth_compare: decode_optional(COMPARE_FUNCTIONS, self.depth_compare)?,
            stencil: wgpu::StencilState {
                front: self.front.resolve()?,
                back: self.back.resolve()?,
                read_mask: self.read_mask,
                write_mask: self.write_mask,
            },
            bias: wgpu::DepthBiasState {
                constant: self.bias,
                slope_scale: self.bias_slope_scale,
                clamp: self.bias_clamp,
            },
        })
    }
}

/// Matches wpe_webgpu_render_pipeline_descriptor.
#[repr(C)]
pub struct RenderPipelineDescriptor {
    pub layout: *const NativePipelineLayout,
    pub vertex: StageDescriptor,
    pub buffers: *const VertexBuffer,
    pub buffer_count: usize,
    /// Null for a depth-only pipeline.
    pub fragment: *const StageDescriptor,
    pub targets: *const ColorTarget,
    pub target_count: usize,
    pub topology: u32,
    pub strip_index_format: u32,
    pub front_face: u32,
    pub cull_mode: u32,
    pub unclipped_depth: bool,
    pub depth_stencil: *const DepthStencil,
    pub sample_count: u32,
    pub sample_mask: u32,
    pub alpha_to_coverage: bool,
}

pub(super) struct ResolvedPipeline<'a> {
    layout: Option<&'a wgpu::PipelineLayout>,
    vertex: Stage<'a>,
    buffers: Vec<ResolvedBuffer>,
    fragment: Option<Stage<'a>>,
    targets: Vec<Option<wgpu::ColorTargetState>>,
    primitive: wgpu::PrimitiveState,
    depth_stencil: Option<wgpu::DepthStencilState>,
    multisample: wgpu::MultisampleState,
}

impl RenderPipelineDescriptor {
    pub(super) unsafe fn resolve<'a>(
        &self,
        identity: &DeviceIdentity,
    ) -> Option<ResolvedPipeline<'a>> {
        let fragment = match unsafe { self.fragment.as_ref() } {
            Some(stage) => Some(unsafe { stage.resolve(identity) }?),
            None => None,
        };
        let depth_stencil = match unsafe { self.depth_stencil.as_ref() } {
            Some(state) => Some(state.resolve()?),
            None => None,
        };
        Some(ResolvedPipeline {
            layout: unsafe { pipeline_layout(self.layout, identity) }?,
            vertex: unsafe { self.vertex.resolve(identity) }?,
            buffers: unsafe { span(self.buffers, self.buffer_count) }?
                .iter()
                .map(|buffer| unsafe { buffer.resolve() })
                .collect::<Option<_>>()?,
            fragment,
            targets: unsafe { span(self.targets, self.target_count) }?
                .iter()
                .map(ColorTarget::resolve)
                .collect::<Option<_>>()?,
            primitive: self.primitive()?,
            depth_stencil,
            multisample: wgpu::MultisampleState {
                count: self.sample_count,
                mask: u64::from(self.sample_mask),
                alpha_to_coverage_enabled: self.alpha_to_coverage,
            },
        })
    }

    fn primitive(&self) -> Option<wgpu::PrimitiveState> {
        Some(wgpu::PrimitiveState {
            topology: decode(TOPOLOGIES, self.topology)?,
            strip_index_format: decode_optional(INDEX_FORMATS, self.strip_index_format)?,
            front_face: decode(FRONT_FACES, self.front_face)?,
            cull_mode: decode(CULL_MODES, self.cull_mode)?,
            unclipped_depth: self.unclipped_depth,
            ..Default::default()
        })
    }
}

impl ResolvedPipeline<'_> {
    pub(super) fn create(&self, device: &wgpu::Device) -> wgpu::RenderPipeline {
        let buffers: Vec<_> = self.buffers.iter().map(ResolvedBuffer::layout).collect();
        device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: self.layout,
            vertex: wgpu::VertexState {
                module: self.vertex.module,
                entry_point: self.vertex.entry,
                compilation_options: self.vertex.options(),
                buffers: &buffers,
            },
            fragment: self.fragment.as_ref().map(|stage| wgpu::FragmentState {
                module: stage.module,
                entry_point: stage.entry,
                compilation_options: stage.options(),
                targets: &self.targets,
            }),
            primitive: self.primitive,
            depth_stencil: self.depth_stencil.clone(),
            multisample: self.multisample,
            multiview_mask: None,
            cache: None,
        })
    }
}
