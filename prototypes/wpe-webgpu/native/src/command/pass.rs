use super::NativeCommandEncoder;
use super::render::{NativeRenderBundle, NativeRenderRecorder, RecorderTarget, RenderCommand};
use crate::enums::{ABSENT, STORE_OPS, decode, optional_count};
use crate::guard::{create, ffi_handle, ffi_success, reject, release, scoped, span};
use crate::texture::NativeTextureView;
use crate::{DeviceIdentity, NativeDevice};

const LOAD_OP_LOAD: u32 = 0;

/// Matches wpe_webgpu_color_attachment. A null view is an empty slot.
#[repr(C)]
pub struct ColorAttachment {
    pub view: *const NativeTextureView,
    pub depth_slice: u32,
    pub resolve_target: *const NativeTextureView,
    pub load_op: u32,
    pub store_op: u32,
    pub clear: [f64; 4],
}

/// Matches wpe_webgpu_depth_stencil_attachment. Absent operations are read-only.
#[repr(C)]
pub struct DepthStencilAttachment {
    pub view: *const NativeTextureView,
    pub depth_load_op: u32,
    pub depth_store_op: u32,
    pub depth_clear: f32,
    pub stencil_load_op: u32,
    pub stencil_store_op: u32,
    pub stencil_clear: u32,
}

/// Matches wpe_webgpu_render_pass_descriptor.
#[repr(C)]
pub struct RenderPassDescriptor {
    pub colors: *const ColorAttachment,
    pub color_count: usize,
    pub depth_stencil: *const DepthStencilAttachment,
    pub occlusion_queries: *const NativeQuerySet,
}

fn operations<V>(load_op: u32, store_op: u32, clear: V) -> Option<wgpu::Operations<V>> {
    let load = if load_op == LOAD_OP_LOAD {
        wgpu::LoadOp::Load
    } else {
        wgpu::LoadOp::Clear(clear)
    };
    Some(wgpu::Operations {
        load,
        store: decode(STORE_OPS, store_op)?,
    })
}

fn optional_operations<V>(
    load_op: u32,
    store_op: u32,
    clear: V,
) -> Option<Option<wgpu::Operations<V>>> {
    match (load_op, store_op) {
        (ABSENT, ABSENT) => Some(None),
        (ABSENT, _) | (_, ABSENT) => reject("An attachment needs both loadOp and storeOp."),
        _ => operations(load_op, store_op, clear).map(Some),
    }
}

impl ColorAttachment {
    unsafe fn resolve(
        &self,
        identity: &DeviceIdentity,
    ) -> Option<Option<wgpu::RenderPassColorAttachment<'_>>> {
        let Some(view) = (unsafe { self.view.as_ref() }) else {
            return Some(None);
        };
        let resolve_target = match unsafe { self.resolve_target.as_ref() } {
            Some(target) => Some(target.for_device(identity)?),
            None => None,
        };
        let [r, g, b, a] = self.clear;
        // A loaded present target is never uninitialized: dmabuf::create_texture
        // submits a full zero-clear before it exposes the imported memory.
        Some(Some(wgpu::RenderPassColorAttachment {
            view: view.for_device(identity)?,
            depth_slice: optional_count(self.depth_slice),
            resolve_target,
            ops: operations(self.load_op, self.store_op, wgpu::Color { r, g, b, a })?,
        }))
    }

    unsafe fn track_present_uses(&self, encoder: &mut NativeCommandEncoder) {
        if let Some(view) = unsafe { self.view.as_ref() } {
            let stores = decode(STORE_OPS, self.store_op) == Some(wgpu::StoreOp::Store);
            encoder.track_present_use(view.present_state(), stores);
        }
        if let Some(target) = unsafe { self.resolve_target.as_ref() } {
            encoder.track_present_use(target.present_state(), true);
        }
    }
}

impl DepthStencilAttachment {
    unsafe fn resolve(
        &self,
        identity: &DeviceIdentity,
    ) -> Option<wgpu::RenderPassDepthStencilAttachment<'_>> {
        Some(wgpu::RenderPassDepthStencilAttachment {
            view: unsafe { self.view.as_ref() }?.for_device(identity)?,
            depth_ops: optional_operations(
                self.depth_load_op,
                self.depth_store_op,
                self.depth_clear,
            )?,
            stencil_ops: optional_operations(
                self.stencil_load_op,
                self.stencil_store_op,
                self.stencil_clear,
            )?,
        })
    }
}

/// The wgpu pass keeps its encoder locked until it ends. wgpu reports the
/// errors of its commands when the command encoder is finished.
pub struct NativeRenderPass {
    pass: Option<wgpu::RenderPass<'static>>,
    device: wgpu::Device,
}

impl NativeRenderPass {
    unsafe fn begin(
        encoder: &mut NativeCommandEncoder,
        descriptor: &RenderPassDescriptor,
    ) -> Option<Self> {
        let identity = encoder.identity.clone();
        let colors = unsafe { span(descriptor.colors, descriptor.color_count) }?;
        let attachments = colors
            .iter()
            .map(|color| unsafe { color.resolve(&identity) })
            .collect::<Option<Vec<_>>>()?;
        let depth_stencil = match unsafe { descriptor.depth_stencil.as_ref() } {
            Some(attachment) => Some(unsafe { attachment.resolve(&identity) }?),
            None => None,
        };
        let occlusion_query_set = match unsafe { descriptor.occlusion_queries.as_ref() } {
            Some(queries) => Some(queries.for_device(&identity)?),
            None => None,
        };
        let pass = encoder.record(|commands| {
            commands
                .begin_render_pass(&wgpu::RenderPassDescriptor {
                    color_attachments: &attachments,
                    depth_stencil_attachment: depth_stencil,
                    occlusion_query_set,
                    ..Default::default()
                })
                .forget_lifetime()
        })?;
        for color in colors {
            unsafe { color.track_present_uses(encoder) };
        }
        Some(Self {
            pass: Some(pass),
            device: encoder.device.clone(),
        })
    }

    pub(super) fn apply(&mut self, command: &RenderCommand) -> Option<()> {
        // The commands of an encoder may only borrow for the pass lifetime, so
        // shorten that lifetime for this command.
        let mut pass: wgpu::RenderPass<'_> = self.pass.take()?;
        command.apply(&mut pass);
        self.pass = Some(pass.forget_lifetime());
        Some(())
    }

    fn end(mut self) -> Option<()> {
        let pass = self.pass.take()?;
        scoped(&self.device, || drop(pass))
    }
}

/// # Safety
/// Non-null handles must be live and the descriptor spans valid for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_pass_begin(
    encoder: *mut NativeCommandEncoder,
    descriptor: *const RenderPassDescriptor,
) -> *mut NativeRenderRecorder {
    ffi_handle(|| {
        let encoder = unsafe { encoder.as_mut() }?;
        let pass = unsafe { NativeRenderPass::begin(encoder, descriptor.as_ref()?) }?;
        Some(NativeRenderRecorder {
            identity: encoder.identity.clone(),
            target: RecorderTarget::Pass(Box::new(pass)),
        })
    })
}

/// # Safety
/// A non-null recorder must be live and serialized for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_pass_end(recorder: *mut NativeRenderRecorder) -> bool {
    ffi_success(|| {
        let recorder = unsafe { recorder.as_mut() }?;
        match std::mem::replace(&mut recorder.target, RecorderTarget::Ended) {
            RecorderTarget::Pass(pass) => pass.end(),
            _ => reject("The render pass has ended."),
        }
    })
}

/// # Safety
/// A non-null recorder must be live and serialized for the call.
unsafe fn with_pass(
    recorder: *mut NativeRenderRecorder,
    operation: impl FnOnce(&mut wgpu::RenderPass<'static>, &DeviceIdentity) -> Option<()>,
) -> bool {
    ffi_success(|| {
        let recorder = unsafe { recorder.as_mut() }?;
        let RecorderTarget::Pass(pass) = &mut recorder.target else {
            return reject("The render pass has ended.");
        };
        operation(pass.pass.as_mut()?, &recorder.identity)
    })
}

/// # Safety
/// A non-null recorder must be live and serialized for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_pass_set_viewport(
    recorder: *mut NativeRenderRecorder,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    min_depth: f32,
    max_depth: f32,
) -> bool {
    unsafe {
        with_pass(recorder, |pass, _| {
            pass.set_viewport(x, y, width, height, min_depth, max_depth);
            Some(())
        })
    }
}

/// # Safety
/// A non-null recorder must be live and serialized for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_pass_set_scissor(
    recorder: *mut NativeRenderRecorder,
    x: u32,
    y: u32,
    width: u32,
    height: u32,
) -> bool {
    unsafe {
        with_pass(recorder, |pass, _| {
            pass.set_scissor_rect(x, y, width, height);
            Some(())
        })
    }
}

/// # Safety
/// A non-null recorder must be live and serialized for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_pass_set_blend_constant(
    recorder: *mut NativeRenderRecorder,
    r: f64,
    g: f64,
    b: f64,
    a: f64,
) -> bool {
    unsafe {
        with_pass(recorder, |pass, _| {
            pass.set_blend_constant(wgpu::Color { r, g, b, a });
            Some(())
        })
    }
}

/// # Safety
/// A non-null recorder must be live and serialized for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_pass_set_stencil_reference(
    recorder: *mut NativeRenderRecorder,
    reference: u32,
) -> bool {
    unsafe {
        with_pass(recorder, |pass, _| {
            pass.set_stencil_reference(reference);
            Some(())
        })
    }
}

/// # Safety
/// A non-null recorder must be live and serialized for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_pass_begin_occlusion_query(
    recorder: *mut NativeRenderRecorder,
    index: u32,
) -> bool {
    unsafe {
        with_pass(recorder, |pass, _| {
            pass.begin_occlusion_query(index);
            Some(())
        })
    }
}

/// # Safety
/// A non-null recorder must be live and serialized for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_pass_end_occlusion_query(
    recorder: *mut NativeRenderRecorder,
) -> bool {
    unsafe {
        with_pass(recorder, |pass, _| {
            pass.end_occlusion_query();
            Some(())
        })
    }
}

/// # Safety
/// Non-null handles must be live, and the bundle span valid, for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_pass_execute_bundles(
    recorder: *mut NativeRenderRecorder,
    bundles: *const *const NativeRenderBundle,
    count: usize,
) -> bool {
    unsafe {
        with_pass(recorder, |pass, identity| {
            let bundles = span(bundles, count)?
                .iter()
                .map(|bundle| bundle.as_ref()?.for_device(identity))
                .collect::<Option<Vec<_>>>()?;
            pass.execute_bundles(bundles);
            Some(())
        })
    }
}

/// A set of occlusion queries. Timestamps need a feature that is not offered.
pub struct NativeQuerySet {
    queries: wgpu::QuerySet,
    identity: DeviceIdentity,
}

impl NativeQuerySet {
    pub(super) fn for_device(&self, identity: &DeviceIdentity) -> Option<&wgpu::QuerySet> {
        self.identity.owned(identity, &self.queries)
    }
}

/// # Safety
/// A non-null device must be live.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_occlusion_query_set_create(
    device: *const NativeDevice,
    count: u32,
) -> *mut NativeQuerySet {
    ffi_handle(|| {
        let device = unsafe { device.as_ref() }?;
        let queries = create(device, || {
            device.device.create_query_set(&wgpu::QuerySetDescriptor {
                label: None,
                ty: wgpu::QueryType::Occlusion,
                count,
            })
        })?;
        Some(NativeQuerySet {
            queries,
            identity: device.identity.clone(),
        })
    })
}

/// # Safety
/// A non-null handle must be live and serialized for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_query_set_destroy(queries: *const NativeQuerySet) {
    ffi_success(|| {
        unsafe { queries.as_ref() }?.queries.destroy();
        Some(())
    });
}

/// # Safety
/// A non-null handle must be owned and may only be released once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_query_set_release(queries: *mut NativeQuerySet) {
    unsafe { release(queries) };
}
