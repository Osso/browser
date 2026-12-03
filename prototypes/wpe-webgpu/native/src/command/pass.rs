use super::pipeline::{NativeBindGroup, NativeRenderPipeline};
use super::{NativeCommandEncoder, ffi_handle, ffi_success, release};
use crate::DeviceIdentity;
use crate::buffer::NativeBuffer;
use crate::texture::NativeTextureView;
use std::{mem::size_of, ops::Range, sync::Arc};

struct BufferRange {
    buffer: wgpu::Buffer,
    range: Range<u64>,
}

impl BufferRange {
    fn new(
        buffer: &NativeBuffer,
        identity: &DeviceIdentity,
        usage: wgpu::BufferUsages,
        offset: u64,
        size: Option<u64>,
        alignment: u64,
    ) -> Option<Self> {
        let buffer = buffer.copy_buffer(identity, usage)?;
        let remaining = buffer.size().checked_sub(offset)?;
        let size = size.unwrap_or(remaining);
        if offset % alignment != 0 || size % alignment != 0 {
            return None;
        }
        if size == 0 || size > remaining {
            return None;
        }
        Some(Self {
            buffer: buffer.clone(),
            range: offset..offset + size,
        })
    }

    fn slice(&self) -> wgpu::BufferSlice<'_> {
        self.buffer.slice(self.range.clone())
    }
}

enum Operation {
    Pipeline(wgpu::RenderPipeline),
    BindGroup(u32, Option<wgpu::BindGroup>, Vec<u32>),
    VertexBuffer(u32, Option<BufferRange>),
    IndexBuffer(BufferRange, wgpu::IndexFormat),
    Viewport([f32; 6]),
    Scissor([u32; 4]),
    Draw(Range<u32>, Range<u32>),
    DrawIndexed(Range<u32>, i32, Range<u32>),
}

impl Operation {
    fn replay(self, pass: &mut wgpu::RenderPass<'_>) {
        match self {
            Self::Pipeline(pipeline) => pass.set_pipeline(&pipeline),
            Self::BindGroup(index, group, offsets) => {
                pass.set_bind_group(index, group.as_ref(), &offsets)
            }
            Self::VertexBuffer(slot, buffer) => {
                pass.set_vertex_buffer(slot, buffer.as_ref().map(BufferRange::slice))
            }
            Self::IndexBuffer(buffer, format) => pass.set_index_buffer(buffer.slice(), format),
            Self::Viewport([x, y, w, h, min, max]) => pass.set_viewport(x, y, w, h, min, max),
            Self::Scissor([x, y, w, h]) => pass.set_scissor_rect(x, y, w, h),
            Self::Draw(vertices, instances) => pass.draw(vertices, instances),
            Self::DrawIndexed(indices, base, instances) => {
                pass.draw_indexed(indices, base, instances)
            }
        }
    }
}

struct Recording {
    view: NativeTextureView,
    load: wgpu::LoadOp<wgpu::Color>,
    operations: Vec<Operation>,
    has_pipeline: bool,
    has_index_buffer: bool,
}

/// Holds only owned Rust resources, not caller-owned C handles or byte spans.
pub struct NativeRenderPass {
    identity: DeviceIdentity,
    encoder_identity: Arc<()>,
    limits: wgpu::Limits,
    recording: Option<Recording>,
}

fn attachment_is_live(view: &NativeTextureView) -> bool {
    // Safety precondition for Load: dmabuf::create_texture must successfully
    // submit a full zero-clear before exposing *any* imported present target.
    // wgpu's initialization tracking alone does not protect imported memory.
    view.present_state()
        .is_none_or(|target| target.can_submit())
}

impl NativeRenderPass {
    fn create(
        encoder: &NativeCommandEncoder,
        view: &NativeTextureView,
        load: wgpu::LoadOp<wgpu::Color>,
    ) -> Option<Self> {
        encoder.encoder.as_ref()?;
        view.attachment(&encoder.identity)?;
        if !attachment_is_live(view) {
            return None;
        }
        Some(Self {
            identity: encoder.identity.clone(),
            encoder_identity: Arc::clone(&encoder.pass_identity),
            limits: encoder.device.limits(),
            recording: Some(Recording {
                view: view.clone(),
                load,
                operations: Vec::new(),
                has_pipeline: false,
                has_index_buffer: false,
            }),
        })
    }

    // Taking the recording first makes both rejection and unwinding terminal.
    fn append(&mut self, build: impl FnOnce(&Self) -> Option<Operation>) -> Option<()> {
        let mut recording = self.recording.take()?;
        if !self.identity.is_live() {
            return None;
        }
        recording.append(build(self)?)?;
        self.recording = Some(recording);
        Some(())
    }

    fn end(&mut self, encoder: &mut NativeCommandEncoder) -> Option<()> {
        let recording = self.recording.take()?;
        if !Arc::ptr_eq(&self.encoder_identity, &encoder.pass_identity) {
            return None;
        }
        if !self.identity.same_live_device(&encoder.identity) {
            return None;
        }
        recording.encode(encoder)
    }
}

impl Recording {
    fn append(&mut self, operation: Operation) -> Option<()> {
        match operation {
            Operation::Pipeline(_) => self.has_pipeline = true,
            Operation::IndexBuffer(..) => self.has_index_buffer = true,
            Operation::Draw(..) if !self.has_pipeline => return None,
            Operation::DrawIndexed(..) if !self.has_pipeline || !self.has_index_buffer => {
                return None;
            }
            _ => {}
        }
        self.operations.push(operation);
        Some(())
    }

    fn encode(self, encoder: &mut NativeCommandEncoder) -> Option<()> {
        let view = self.view.attachment(&encoder.identity)?;
        if !attachment_is_live(&self.view) {
            return None;
        }
        let target = self.view.present_state();
        let attachment = wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: self.load,
                store: wgpu::StoreOp::Store,
            },
        };
        encoder.record_stored_color(target, |commands| {
            let mut pass = commands.begin_render_pass(&wgpu::RenderPassDescriptor {
                color_attachments: &[Some(attachment)],
                ..Default::default()
            });
            for operation in self.operations {
                operation.replay(&mut pass);
            }
        })
    }
}

fn color_load(load: bool, channels: [f64; 4]) -> Option<wgpu::LoadOp<wgpu::Color>> {
    if load {
        return Some(wgpu::LoadOp::Load);
    }
    if !channels.iter().all(|value| value.is_finite()) {
        return None;
    }
    let [r, g, b, a] = channels;
    Some(wgpu::LoadOp::Clear(wgpu::Color { r, g, b, a }))
}

unsafe fn append(
    pass: *mut NativeRenderPass,
    build: impl FnOnce(&NativeRenderPass) -> Option<Operation>,
) -> bool {
    ffi_success(|| unsafe { pass.as_mut() }?.append(build))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_pass_create(
    encoder: *mut NativeCommandEncoder,
    view: *const NativeTextureView,
    load: bool,
    r: f64,
    g: f64,
    b: f64,
    a: f64,
) -> *mut NativeRenderPass {
    ffi_handle(|| {
        let encoder = unsafe { encoder.as_ref() }?;
        let view = unsafe { view.as_ref() }?;
        NativeRenderPass::create(encoder, view, color_load(load, [r, g, b, a])?)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_pass_set_pipeline(
    pass: *mut NativeRenderPass,
    pipeline: *const NativeRenderPipeline,
) -> bool {
    unsafe {
        append(pass, |pass| {
            let pipeline = pipeline.as_ref()?.for_device(&pass.identity)?;
            Some(Operation::Pipeline(pipeline.clone()))
        })
    }
}

unsafe fn copy_offsets(
    offsets: *const u32,
    count: usize,
    limits: &wgpu::Limits,
) -> Option<Vec<u32>> {
    let maximum = u64::from(limits.max_dynamic_uniform_buffers_per_pipeline_layout)
        + u64::from(limits.max_dynamic_storage_buffers_per_pipeline_layout);
    if count == 0 {
        return Some(Vec::new());
    }
    if count > isize::MAX as usize / size_of::<u32>() || count as u64 > maximum {
        return None;
    }
    if offsets.is_null() || !offsets.is_aligned() {
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts(offsets, count) }.to_vec())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_pass_set_bind_group(
    pass: *mut NativeRenderPass,
    index: u32,
    group: *const NativeBindGroup,
    offsets: *const u32,
    count: usize,
) -> bool {
    unsafe {
        append(pass, |pass| {
            if index >= pass.limits.max_bind_groups {
                return None;
            }
            let group = match group.as_ref() {
                Some(group) => Some(group.for_device(&pass.identity)?.clone()),
                None if count == 0 => None,
                None => return None,
            };
            let offsets = copy_offsets(offsets, count, &pass.limits)?;
            Some(Operation::BindGroup(index, group, offsets))
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_pass_set_vertex_buffer(
    pass: *mut NativeRenderPass,
    slot: u32,
    buffer: *const NativeBuffer,
    offset: u64,
    size: u64,
    has_size: bool,
) -> bool {
    unsafe {
        append(pass, |pass| {
            if slot >= pass.limits.max_vertex_buffers {
                return None;
            }
            let range = match buffer.as_ref() {
                Some(buffer) => Some(BufferRange::new(
                    buffer,
                    &pass.identity,
                    wgpu::BufferUsages::VERTEX,
                    offset,
                    has_size.then_some(size),
                    wgpu::VERTEX_ALIGNMENT,
                )?),
                None if offset == 0 && !has_size => None,
                None => return None,
            };
            Some(Operation::VertexBuffer(slot, range))
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_pass_set_index_buffer(
    pass: *mut NativeRenderPass,
    buffer: *const NativeBuffer,
    index_bytes: u32,
    offset: u64,
    size: u64,
    has_size: bool,
) -> bool {
    unsafe {
        append(pass, |pass| {
            let format = match index_bytes {
                2 => wgpu::IndexFormat::Uint16,
                4 => wgpu::IndexFormat::Uint32,
                _ => return None,
            };
            let range = BufferRange::new(
                buffer.as_ref()?,
                &pass.identity,
                wgpu::BufferUsages::INDEX,
                offset,
                has_size.then_some(size),
                u64::from(index_bytes),
            )?;
            Some(Operation::IndexBuffer(range, format))
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_pass_set_viewport(
    pass: *mut NativeRenderPass,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    min: f32,
    max: f32,
) -> bool {
    unsafe {
        append(pass, |_| {
            let values = [x, y, w, h, min, max];
            if !values.iter().all(|value| value.is_finite()) {
                return None;
            }
            Some(Operation::Viewport(values))
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_pass_set_scissor(
    pass: *mut NativeRenderPass,
    x: u32,
    y: u32,
    w: u32,
    h: u32,
) -> bool {
    unsafe {
        append(pass, |_| {
            x.checked_add(w)?;
            y.checked_add(h)?;
            Some(Operation::Scissor([x, y, w, h]))
        })
    }
}

fn draw_range(first: u32, count: u32) -> Option<Range<u32>> {
    Some(first..first.checked_add(count)?)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_pass_draw(
    pass: *mut NativeRenderPass,
    vertices: u32,
    instances: u32,
    first_vertex: u32,
    first_instance: u32,
) -> bool {
    unsafe {
        append(pass, |_| {
            Some(Operation::Draw(
                draw_range(first_vertex, vertices)?,
                draw_range(first_instance, instances)?,
            ))
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_pass_draw_indexed(
    pass: *mut NativeRenderPass,
    indices: u32,
    instances: u32,
    first_index: u32,
    base_vertex: i32,
    first_instance: u32,
) -> bool {
    unsafe {
        append(pass, |_| {
            Some(Operation::DrawIndexed(
                draw_range(first_index, indices)?,
                base_vertex,
                draw_range(first_instance, instances)?,
            ))
        })
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_pass_end(
    pass: *mut NativeRenderPass,
    encoder: *mut NativeCommandEncoder,
) -> bool {
    ffi_success(|| {
        let pass = unsafe { pass.as_mut() }?;
        let Some(encoder) = (unsafe { encoder.as_mut() }) else {
            pass.recording = None;
            return None;
        };
        pass.end(encoder)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_pass_release(pass: *mut NativeRenderPass) {
    unsafe { release(pass) };
}

#[cfg(test)]
mod tests;
