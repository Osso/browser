//! The draw commands that render passes and render bundles share.

use super::pipeline::{NativeBindGroup, NativeRenderPipeline};
use crate::DeviceIdentity;
use crate::buffer::NativeBuffer;
use crate::enums::{ABSENT, INDEX_FORMATS, TEXTURE_FORMATS, decode, decode_optional};
use crate::guard::{create, ffi_handle, ffi_success, reject, release, span};
use crate::{NativeDevice, command::pass::NativeRenderPass};
use std::ops::Range;
use wgpu::util::RenderEncoder;

pub(super) struct BufferRange {
    buffer: wgpu::Buffer,
    range: Range<u64>,
}

impl BufferRange {
    fn new(
        buffer: &NativeBuffer,
        identity: &DeviceIdentity,
        offset: u64,
        size: Option<u64>,
    ) -> Option<Self> {
        let buffer = buffer.for_device(identity)?;
        let end = match size {
            Some(size) => offset.checked_add(size),
            None => Some(buffer.size()),
        };
        match end {
            Some(end) if offset <= end && end <= buffer.size() => Some(Self {
                buffer: buffer.clone(),
                range: offset..end,
            }),
            _ => reject("The buffer range is outside the buffer."),
        }
    }

    fn slice(&self) -> wgpu::BufferSlice<'_> {
        self.buffer.slice(self.range.clone())
    }
}

pub(super) enum RenderCommand {
    Pipeline(wgpu::RenderPipeline),
    BindGroup(u32, Option<wgpu::BindGroup>, Vec<u32>),
    VertexBuffer(u32, Option<BufferRange>),
    IndexBuffer(BufferRange, wgpu::IndexFormat),
    Draw(Range<u32>, Range<u32>),
    DrawIndexed(Range<u32>, i32, Range<u32>),
    DrawIndirect(wgpu::Buffer, u64),
    DrawIndexedIndirect(wgpu::Buffer, u64),
}

impl RenderCommand {
    pub(super) fn apply<'a>(&'a self, encoder: &mut impl RenderEncoder<'a>) {
        match self {
            Self::Pipeline(pipeline) => encoder.set_pipeline(pipeline),
            Self::BindGroup(index, group, offsets) => {
                encoder.set_bind_group(*index, group.as_ref(), offsets)
            }
            Self::VertexBuffer(slot, buffer) => {
                encoder.set_vertex_buffer(*slot, buffer.as_ref().map(BufferRange::slice))
            }
            Self::IndexBuffer(buffer, format) => encoder.set_index_buffer(buffer.slice(), *format),
            Self::Draw(vertices, instances) => encoder.draw(vertices.clone(), instances.clone()),
            Self::DrawIndexed(indices, base, instances) => {
                encoder.draw_indexed(indices.clone(), *base, instances.clone())
            }
            Self::DrawIndirect(buffer, offset) => encoder.draw_indirect(buffer, *offset),
            Self::DrawIndexedIndirect(buffer, offset) => {
                encoder.draw_indexed_indirect(buffer, *offset)
            }
        }
    }
}

/// A pass encodes each command at once. A bundle keeps its commands until it is
/// finished, because its wgpu encoder borrows their resources.
pub struct NativeRenderRecorder {
    pub(super) identity: DeviceIdentity,
    pub(super) target: RecorderTarget,
}

pub(super) enum RecorderTarget {
    Pass(Box<NativeRenderPass>),
    Bundle(BundleRecording),
    Ended,
}

pub(super) struct BundleRecording {
    color_formats: Vec<Option<wgpu::TextureFormat>>,
    depth_stencil: Option<wgpu::RenderBundleDepthStencil>,
    sample_count: u32,
    commands: Vec<RenderCommand>,
}

impl NativeRenderRecorder {
    fn record(&mut self, command: RenderCommand) -> Option<()> {
        match &mut self.target {
            RecorderTarget::Pass(pass) => pass.apply(&command),
            RecorderTarget::Bundle(bundle) => {
                bundle.commands.push(command);
                Some(())
            }
            RecorderTarget::Ended => reject("The render encoder has ended."),
        }
    }
}

/// Matches wpe_webgpu_render_bundle_descriptor.
#[repr(C)]
pub struct RenderBundleDescriptor {
    pub color_formats: *const u32,
    pub color_format_count: usize,
    pub depth_stencil_format: u32,
    pub depth_read_only: bool,
    pub stencil_read_only: bool,
    pub sample_count: u32,
}

pub struct NativeRenderBundle {
    bundle: wgpu::RenderBundle,
    identity: DeviceIdentity,
}

impl NativeRenderBundle {
    pub(super) fn for_device(&self, identity: &DeviceIdentity) -> Option<&wgpu::RenderBundle> {
        self.identity.owned(identity, &self.bundle)
    }
}

impl BundleRecording {
    unsafe fn new(descriptor: &RenderBundleDescriptor) -> Option<Self> {
        let formats = unsafe { span(descriptor.color_formats, descriptor.color_format_count) }?;
        let color_formats = formats
            .iter()
            .map(|format| decode_optional(TEXTURE_FORMATS, *format))
            .collect::<Option<Vec<_>>>()?;
        let depth_stencil = match descriptor.depth_stencil_format {
            ABSENT => None,
            format => Some(wgpu::RenderBundleDepthStencil {
                format: decode(TEXTURE_FORMATS, format)?,
                depth_read_only: descriptor.depth_read_only,
                stencil_read_only: descriptor.stencil_read_only,
            }),
        };
        Some(Self {
            color_formats,
            depth_stencil,
            sample_count: descriptor.sample_count,
            commands: Vec::new(),
        })
    }

    fn finish(self, device: &NativeDevice) -> Option<NativeRenderBundle> {
        let bundle = create(device, || {
            let mut encoder =
                device
                    .device
                    .create_render_bundle_encoder(&wgpu::RenderBundleEncoderDescriptor {
                        label: None,
                        color_formats: &self.color_formats,
                        depth_stencil: self.depth_stencil,
                        sample_count: self.sample_count,
                        multiview: None,
                    });
            for command in &self.commands {
                command.apply(&mut encoder);
            }
            encoder.finish(&Default::default())
        })?;
        Some(NativeRenderBundle {
            bundle,
            identity: device.identity.clone(),
        })
    }
}

/// # Safety
/// A non-null recorder must be live and serialized for the call.
unsafe fn record(
    recorder: *mut NativeRenderRecorder,
    build: impl FnOnce(&DeviceIdentity) -> Option<RenderCommand>,
) -> bool {
    ffi_success(|| {
        let recorder = unsafe { recorder.as_mut() }?;
        let command = build(&recorder.identity)?;
        recorder.record(command)
    })
}

/// # Safety
/// The device must be live and the format span valid for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_bundle_recorder_create(
    device: *const NativeDevice,
    descriptor: *const RenderBundleDescriptor,
) -> *mut NativeRenderRecorder {
    ffi_handle(|| {
        let device = unsafe { device.as_ref() }?;
        let recording = unsafe { BundleRecording::new(descriptor.as_ref()?) }?;
        Some(NativeRenderRecorder {
            identity: device.identity.clone(),
            target: RecorderTarget::Bundle(recording),
        })
    })
}

/// # Safety
/// Both handles must be live and serialized for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_recorder_finish_bundle(
    recorder: *mut NativeRenderRecorder,
    device: *const NativeDevice,
) -> *mut NativeRenderBundle {
    ffi_handle(|| {
        let recorder = unsafe { recorder.as_mut() }?;
        let device = unsafe { device.as_ref() }?;
        recorder.identity.owned(&device.identity, recorder)?;
        match std::mem::replace(&mut recorder.target, RecorderTarget::Ended) {
            RecorderTarget::Bundle(bundle) => bundle.finish(device),
            _ => reject("The render bundle encoder has ended."),
        }
    })
}

/// # Safety
/// A non-null handle must be owned and may only be released once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_bundle_release(bundle: *mut NativeRenderBundle) {
    unsafe { release(bundle) };
}

/// # Safety
/// A non-null handle must be owned and may only be released once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_recorder_release(recorder: *mut NativeRenderRecorder) {
    unsafe { release(recorder) };
}

/// # Safety
/// Non-null handles must be live and serialized for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_set_pipeline(
    recorder: *mut NativeRenderRecorder,
    pipeline: *const NativeRenderPipeline,
) -> bool {
    unsafe {
        record(recorder, |identity| {
            let pipeline = pipeline.as_ref()?.for_device(identity)?;
            Some(RenderCommand::Pipeline(pipeline.clone()))
        })
    }
}

/// # Safety
/// Non-null handles must be live, and the offsets span valid, for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_set_bind_group(
    recorder: *mut NativeRenderRecorder,
    index: u32,
    group: *const NativeBindGroup,
    offsets: *const u32,
    count: usize,
) -> bool {
    unsafe {
        record(recorder, |identity| {
            let group = match group.as_ref() {
                Some(group) => Some(group.for_device(identity)?.clone()),
                None => None,
            };
            let offsets = span(offsets, count)?.to_vec();
            Some(RenderCommand::BindGroup(index, group, offsets))
        })
    }
}

/// # Safety
/// Non-null handles must be live and serialized for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_set_vertex_buffer(
    recorder: *mut NativeRenderRecorder,
    slot: u32,
    buffer: *const NativeBuffer,
    offset: u64,
    size: u64,
    has_size: bool,
) -> bool {
    unsafe {
        record(recorder, |identity| {
            let size = has_size.then_some(size);
            let range = match buffer.as_ref() {
                Some(buffer) => Some(BufferRange::new(buffer, identity, offset, size)?),
                None => None,
            };
            Some(RenderCommand::VertexBuffer(slot, range))
        })
    }
}

/// # Safety
/// Non-null handles must be live and serialized for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_set_index_buffer(
    recorder: *mut NativeRenderRecorder,
    buffer: *const NativeBuffer,
    format: u32,
    offset: u64,
    size: u64,
    has_size: bool,
) -> bool {
    unsafe {
        record(recorder, |identity| {
            let size = has_size.then_some(size);
            let range = BufferRange::new(buffer.as_ref()?, identity, offset, size)?;
            Some(RenderCommand::IndexBuffer(
                range,
                decode(INDEX_FORMATS, format)?,
            ))
        })
    }
}

fn draw_range(first: u32, count: u32) -> Option<Range<u32>> {
    match first.checked_add(count) {
        Some(end) => Some(first..end),
        None => reject("The draw range is too large."),
    }
}

/// # Safety
/// A non-null recorder must be live and serialized for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_draw(
    recorder: *mut NativeRenderRecorder,
    vertices: u32,
    instances: u32,
    first_vertex: u32,
    first_instance: u32,
) -> bool {
    unsafe {
        record(recorder, |_| {
            Some(RenderCommand::Draw(
                draw_range(first_vertex, vertices)?,
                draw_range(first_instance, instances)?,
            ))
        })
    }
}

/// # Safety
/// A non-null recorder must be live and serialized for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_draw_indexed(
    recorder: *mut NativeRenderRecorder,
    indices: u32,
    instances: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
) -> bool {
    unsafe {
        record(recorder, |_| {
            Some(RenderCommand::DrawIndexed(
                draw_range(first_index, indices)?,
                base_vertex,
                draw_range(first_instance, instances)?,
            ))
        })
    }
}

/// # Safety
/// Non-null handles must be live and serialized for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_draw_indirect(
    recorder: *mut NativeRenderRecorder,
    buffer: *const NativeBuffer,
    offset: u64,
    indexed: bool,
) -> bool {
    unsafe {
        record(recorder, |identity| {
            let buffer = buffer.as_ref()?.for_device(identity)?.clone();
            Some(if indexed {
                RenderCommand::DrawIndexedIndirect(buffer, offset)
            } else {
                RenderCommand::DrawIndirect(buffer, offset)
            })
        })
    }
}
