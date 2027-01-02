pub(crate) mod bind_group;
pub(crate) mod descriptor;
pub(crate) mod layout_entries;

pub(crate) use bind_group::NativeBindGroup;

use crate::guard::{create, ffi_handle, release, span};
use crate::{DeviceIdentity, NativeDevice};
use descriptor::{RenderPipelineDescriptor, StageDescriptor};
use layout_entries::BindGroupLayoutEntry;

pub struct NativeRenderPipeline {
    pipeline: wgpu::RenderPipeline,
    identity: DeviceIdentity,
}

impl NativeRenderPipeline {
    pub(super) fn for_device(&self, identity: &DeviceIdentity) -> Option<&wgpu::RenderPipeline> {
        self.identity.owned(identity, &self.pipeline)
    }
}

pub struct NativeComputePipeline {
    pipeline: wgpu::ComputePipeline,
    identity: DeviceIdentity,
}

impl NativeComputePipeline {
    pub(super) fn for_device(&self, identity: &DeviceIdentity) -> Option<&wgpu::ComputePipeline> {
        self.identity.owned(identity, &self.pipeline)
    }
}

/// Explicit and pipeline-derived layouts own the native resource and retain
/// its originating device identity until release.
pub struct NativeBindGroupLayout {
    layout: wgpu::BindGroupLayout,
    identity: DeviceIdentity,
}

impl NativeBindGroupLayout {
    fn for_device(&self, identity: &DeviceIdentity) -> Option<&wgpu::BindGroupLayout> {
        self.identity.owned(identity, &self.layout)
    }

    fn create(
        device: &NativeDevice,
        operation: impl FnOnce() -> wgpu::BindGroupLayout,
    ) -> Option<Self> {
        Some(Self {
            layout: create(device, operation)?,
            identity: device.identity.clone(),
        })
    }
}

pub struct NativePipelineLayout {
    layout: wgpu::PipelineLayout,
    identity: DeviceIdentity,
}

impl NativePipelineLayout {
    fn for_device(&self, identity: &DeviceIdentity) -> Option<&wgpu::PipelineLayout> {
        self.identity.owned(identity, &self.layout)
    }
}

/// A null layout means that wgpu derives it from the shaders.
unsafe fn pipeline_layout<'a>(
    layout: *const NativePipelineLayout,
    identity: &DeviceIdentity,
) -> Option<Option<&'a wgpu::PipelineLayout>> {
    match unsafe { layout.as_ref() } {
        Some(layout) => layout.for_device(identity).map(Some),
        None => Some(None),
    }
}

/// # Safety
/// The device must be live, and every pointer and span of the descriptor must
/// be valid for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_pipeline_create(
    device: *const NativeDevice,
    descriptor: *const RenderPipelineDescriptor,
) -> *mut NativeRenderPipeline {
    ffi_handle(|| {
        let device = unsafe { device.as_ref() }?;
        let resolved = unsafe { descriptor.as_ref()?.resolve(&device.identity) }?;
        Some(NativeRenderPipeline {
            pipeline: create(device, || resolved.create(&device.device))?,
            identity: device.identity.clone(),
        })
    })
}

/// # Safety
/// The device must be live, and the handles and spans valid for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_compute_pipeline_create(
    device: *const NativeDevice,
    layout: *const NativePipelineLayout,
    stage: *const StageDescriptor,
) -> *mut NativeComputePipeline {
    ffi_handle(|| {
        let device = unsafe { device.as_ref() }?;
        let layout = unsafe { pipeline_layout(layout, &device.identity) }?;
        let stage = unsafe { stage.as_ref()?.resolve(&device.identity) }?;
        let pipeline = create(device, || {
            device
                .device
                .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: None,
                    layout,
                    module: stage.module,
                    entry_point: stage.entry,
                    compilation_options: stage.options(),
                    cache: None,
                })
        })?;
        Some(NativeComputePipeline {
            pipeline,
            identity: device.identity.clone(),
        })
    })
}

/// # Safety
/// Non-null device and group handles must be valid and borrowed for the call,
/// and the span must hold count handles.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_pipeline_layout_create(
    device: *const NativeDevice,
    groups: *const *const NativeBindGroupLayout,
    count: usize,
) -> *mut NativePipelineLayout {
    ffi_handle(|| {
        let device = unsafe { device.as_ref() }?;
        let groups = unsafe { span(groups, count) }?
            .iter()
            .map(|group| {
                let group = unsafe { group.as_ref() }?;
                group.for_device(&device.identity).map(Some)
            })
            .collect::<Option<Vec<_>>>()?;
        let layout = create(device, || {
            device
                .device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: None,
                    bind_group_layouts: &groups,
                    immediate_size: 0,
                })
        })?;
        Some(NativePipelineLayout {
            layout,
            identity: device.identity.clone(),
        })
    })
}

/// # Safety
/// A non-null handle must be owned and may only be released once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_pipeline_layout_release(layout: *mut NativePipelineLayout) {
    unsafe { release(layout) };
}

/// # Safety
/// A non-null device must be live and the span must hold count entries.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_bind_group_layout_create(
    device: *const NativeDevice,
    entries: *const BindGroupLayoutEntry,
    count: usize,
) -> *mut NativeBindGroupLayout {
    ffi_handle(|| {
        let device = unsafe { device.as_ref() }?;
        let entries = unsafe { span(entries, count) }?
            .iter()
            .map(BindGroupLayoutEntry::resolve)
            .collect::<Option<Vec<_>>>()?;
        NativeBindGroupLayout::create(device, || {
            device
                .device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: None,
                    entries: &entries,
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
        let pipeline = unsafe { pipeline.as_ref() }?.for_device(&device.identity)?;
        NativeBindGroupLayout::create(device, || pipeline.get_bind_group_layout(index))
    })
}

/// # Safety
/// Non-null device and pipeline handles must be live and borrowed for the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_compute_pipeline_get_bind_group_layout(
    device: *const NativeDevice,
    pipeline: *const NativeComputePipeline,
    index: u32,
) -> *mut NativeBindGroupLayout {
    ffi_handle(|| {
        let device = unsafe { device.as_ref() }?;
        let pipeline = unsafe { pipeline.as_ref() }?.for_device(&device.identity)?;
        NativeBindGroupLayout::create(device, || pipeline.get_bind_group_layout(index))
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
/// A non-null handle must be owned and may only be released once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_render_pipeline_release(pipeline: *mut NativeRenderPipeline) {
    unsafe { release(pipeline) };
}

/// # Safety
/// A non-null handle must be owned and may only be released once.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_compute_pipeline_release(pipeline: *mut NativeComputePipeline) {
    unsafe { release(pipeline) };
}
