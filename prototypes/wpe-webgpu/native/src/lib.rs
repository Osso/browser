mod buffer;
mod command;
mod dmabuf;
mod enums;
mod guard;
mod sampler;
mod shader;
mod texture;
mod upload;

use std::ffi::{CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Duration;

/// Opaque owning handle. The adapter is dropped before its instance.
pub struct NativeAdapter {
    name: CString,
    limits: NativeLimits,
    adapter: wgpu::Adapter,
    _instance: wgpu::Instance,
}

/// Layout matches wpe_webgpu_limits in the public C header.
#[repr(C)]
#[derive(Debug, PartialEq, Eq)]
pub struct NativeLimits {
    max_texture_dimension_1d: u32,
    max_texture_dimension_2d: u32,
    max_texture_dimension_3d: u32,
    max_texture_array_layers: u32,
    max_bind_groups: u32,
    max_bind_groups_plus_vertex_buffers: u32,
    max_bindings_per_bind_group: u32,
    max_dynamic_uniform_buffers_per_pipeline_layout: u32,
    max_dynamic_storage_buffers_per_pipeline_layout: u32,
    max_sampled_textures_per_shader_stage: u32,
    max_samplers_per_shader_stage: u32,
    max_storage_buffers_per_shader_stage: u32,
    max_storage_textures_per_shader_stage: u32,
    max_uniform_buffers_per_shader_stage: u32,
    max_uniform_buffer_binding_size: u64,
    max_storage_buffer_binding_size: u64,
    min_uniform_buffer_offset_alignment: u32,
    min_storage_buffer_offset_alignment: u32,
    max_vertex_buffers: u32,
    max_buffer_size: u64,
    max_vertex_attributes: u32,
    max_vertex_buffer_array_stride: u32,
    max_inter_stage_shader_variables: u32,
    max_color_attachments: u32,
    max_color_attachment_bytes_per_sample: u32,
    max_compute_workgroup_storage_size: u32,
    max_compute_invocations_per_workgroup: u32,
    max_compute_workgroup_size_x: u32,
    max_compute_workgroup_size_y: u32,
    max_compute_workgroup_size_z: u32,
    max_compute_workgroups_per_dimension: u32,
    max_storage_buffers_in_fragment_stage: u32,
    max_storage_textures_in_fragment_stage: u32,
    max_storage_buffers_in_vertex_stage: u32,
    max_storage_textures_in_vertex_stage: u32,
}

impl NativeLimits {
    fn from_adapter(adapter: &wgpu::Adapter) -> Self {
        Self::from_limits(adapter.limits(), adapter.get_downlevel_capabilities().flags)
    }

    fn from_limits(limits: wgpu::Limits, flags: wgpu::DownlevelFlags) -> Self {
        // wgpu reports common per-stage storage binding limits. Buffer stage
        // availability is restricted by downlevel flags; storage texture
        // binding access modes are validated separately by wgpu.
        let fragment_storage = flags.contains(wgpu::DownlevelFlags::FRAGMENT_STORAGE);
        let vertex_storage = flags.contains(wgpu::DownlevelFlags::VERTEX_STORAGE);
        Self {
            max_texture_dimension_1d: limits.max_texture_dimension_1d,
            max_texture_dimension_2d: limits.max_texture_dimension_2d,
            max_texture_dimension_3d: limits.max_texture_dimension_3d,
            max_texture_array_layers: limits.max_texture_array_layers,
            max_bind_groups: limits.max_bind_groups,
            max_bind_groups_plus_vertex_buffers: limits.max_bind_groups_plus_vertex_buffers,
            max_bindings_per_bind_group: limits.max_bindings_per_bind_group,
            max_dynamic_uniform_buffers_per_pipeline_layout: limits
                .max_dynamic_uniform_buffers_per_pipeline_layout,
            max_dynamic_storage_buffers_per_pipeline_layout: limits
                .max_dynamic_storage_buffers_per_pipeline_layout,
            max_sampled_textures_per_shader_stage: limits.max_sampled_textures_per_shader_stage,
            max_samplers_per_shader_stage: limits.max_samplers_per_shader_stage,
            max_storage_buffers_per_shader_stage: limits.max_storage_buffers_per_shader_stage,
            max_storage_textures_per_shader_stage: limits.max_storage_textures_per_shader_stage,
            max_uniform_buffers_per_shader_stage: limits.max_uniform_buffers_per_shader_stage,
            max_uniform_buffer_binding_size: limits.max_uniform_buffer_binding_size,
            max_storage_buffer_binding_size: limits.max_storage_buffer_binding_size,
            min_uniform_buffer_offset_alignment: limits.min_uniform_buffer_offset_alignment,
            min_storage_buffer_offset_alignment: limits.min_storage_buffer_offset_alignment,
            max_vertex_buffers: limits.max_vertex_buffers,
            max_buffer_size: limits.max_buffer_size,
            max_vertex_attributes: limits.max_vertex_attributes,
            max_vertex_buffer_array_stride: limits.max_vertex_buffer_array_stride,
            max_inter_stage_shader_variables: limits.max_inter_stage_shader_variables,
            max_color_attachments: limits.max_color_attachments,
            max_color_attachment_bytes_per_sample: limits.max_color_attachment_bytes_per_sample,
            max_compute_workgroup_storage_size: limits.max_compute_workgroup_storage_size,
            max_compute_invocations_per_workgroup: limits.max_compute_invocations_per_workgroup,
            max_compute_workgroup_size_x: limits.max_compute_workgroup_size_x,
            max_compute_workgroup_size_y: limits.max_compute_workgroup_size_y,
            max_compute_workgroup_size_z: limits.max_compute_workgroup_size_z,
            max_compute_workgroups_per_dimension: limits.max_compute_workgroups_per_dimension,
            max_storage_buffers_in_fragment_stage: if fragment_storage {
                limits.max_storage_buffers_per_shader_stage
            } else {
                0
            },
            max_storage_textures_in_fragment_stage: limits.max_storage_textures_per_shader_stage,
            max_storage_buffers_in_vertex_stage: if vertex_storage {
                limits.max_storage_buffers_per_shader_stage
            } else {
                0
            },
            max_storage_textures_in_vertex_stage: limits.max_storage_textures_per_shader_stage,
        }
    }
}

const POWER_DEFAULT: u32 = 0;
const POWER_LOW: u32 = 1;
const POWER_HIGH: u32 = 2;

fn hardware_priority(info: &wgpu::AdapterInfo, power_preference: u32) -> Option<u8> {
    if info.backend != wgpu::Backend::Vulkan {
        return None;
    }
    match info.device_type {
        wgpu::DeviceType::DiscreteGpu => Some(u8::from(power_preference == POWER_LOW)),
        wgpu::DeviceType::IntegratedGpu => Some(u8::from(power_preference != POWER_LOW)),
        _ => None,
    }
}

fn discover_hardware_adapter(power_preference: u32) -> Option<NativeAdapter> {
    let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
        backends: wgpu::Backends::VULKAN,
        ..wgpu::InstanceDescriptor::new_without_display_handle()
    });
    let adapters = pollster::block_on(instance.enumerate_adapters(wgpu::Backends::VULKAN));
    let (adapter, info, _) = adapters
        .into_iter()
        .filter_map(|adapter| {
            let info = adapter.get_info();
            let priority = hardware_priority(&info, power_preference)?;
            Some((adapter, info, priority))
        })
        .min_by_key(|(_, _, priority)| *priority)?;
    let name = CString::new(info.name).ok()?;
    let limits = NativeLimits::from_adapter(&adapter);
    Some(NativeAdapter {
        name,
        limits,
        adapter,
        _instance: instance,
    })
}

/// Returns null if no physical Vulkan GPU is available or discovery fails.
#[unsafe(no_mangle)]
pub extern "C" fn wpe_webgpu_adapter_create(
    power_preference: u32,
    force_fallback_adapter: bool,
) -> *mut NativeAdapter {
    if force_fallback_adapter || !matches!(power_preference, POWER_DEFAULT | POWER_LOW | POWER_HIGH)
    {
        return ptr::null_mut();
    }
    match catch_unwind(|| discover_hardware_adapter(power_preference)) {
        Ok(Some(adapter)) => Box::into_raw(Box::new(adapter)),
        Ok(None) => ptr::null_mut(),
        Err(payload) => {
            // A custom panic payload can itself panic on drop.
            std::mem::forget(payload);
            ptr::null_mut()
        }
    }
}

/// Returns a stable, NUL-terminated UTF-8 name, or null for a null handle.
///
/// # Safety
/// A non-null handle must be live for this call and all uses of the returned pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_adapter_name(adapter: *const NativeAdapter) -> *const c_char {
    match unsafe { adapter.as_ref() } {
        Some(adapter) => adapter.name.as_ptr(),
        None => ptr::null(),
    }
}

/// Returns the borrowed adapter limits, or null for a null handle.
///
/// # Safety
/// A non-null handle must be live for this call and all uses of the returned pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_adapter_limits(
    adapter: *const NativeAdapter,
) -> *const NativeLimits {
    match unsafe { adapter.as_ref() } {
        Some(adapter) => ptr::from_ref(&adapter.limits),
        None => ptr::null(),
    }
}

/// Releases the handle and its name. A null handle is a no-op.
///
/// # Safety
/// A non-null handle must have come from create and must not have been destroyed.
/// No concurrent use of the handle or its name is allowed during destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_adapter_destroy(adapter: *mut NativeAdapter) {
    if adapter.is_null() {
        return;
    }
    // Destruction consumes the handle; no state is reused after unwinding.
    let destroy = AssertUnwindSafe(|| drop(unsafe { Box::from_raw(adapter) }));
    if let Err(payload) = catch_unwind(destroy) {
        std::mem::forget(payload);
    }
}

/// Identity is independent of wgpu's instance-local object IDs.
#[derive(Clone)]
pub(crate) struct DeviceIdentity(Arc<AtomicBool>);

impl DeviceIdentity {
    fn new() -> Self {
        Self(Arc::new(AtomicBool::new(false)))
    }

    pub(crate) fn is_live(&self) -> bool {
        !self.0.load(Ordering::Relaxed)
    }

    pub(crate) fn same_live_device(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) && self.is_live()
    }

    fn mark_destroyed(&self) -> bool {
        !self.0.swap(true, Ordering::Relaxed)
    }
}

/// Opaque owning handle. The queue is dropped before its device.
pub struct NativeDevice {
    queue: wgpu::Queue,
    device: wgpu::Device,
    limits: NativeLimits,
    identity: DeviceIdentity,
    gbm: Option<dmabuf::GbmDevice>,
}

impl NativeDevice {
    fn request(adapter: &NativeAdapter) -> Result<Self, wgpu::RequestDeviceError> {
        let descriptor = wgpu::DeviceDescriptor::default();
        let (device, queue) = pollster::block_on(adapter.adapter.request_device(&descriptor))?;
        Ok(Self::from_parts(adapter, device, queue, None))
    }

    fn from_parts(
        adapter: &NativeAdapter,
        device: wgpu::Device,
        queue: wgpu::Queue,
        gbm: Option<dmabuf::GbmDevice>,
    ) -> Self {
        let limits = NativeLimits::from_limits(
            device.limits(),
            adapter.adapter.get_downlevel_capabilities().flags,
        );
        let identity = DeviceIdentity::new();
        let lost = identity.clone();
        device.set_device_lost_callback(move |_, _| {
            lost.mark_destroyed();
        });
        Self {
            queue,
            device,
            limits,
            identity,
            gbm,
        }
    }

    fn wait_idle(&self, timeout: Duration) -> bool {
        if !self.identity.is_live() {
            return false;
        }
        // Flush any scheduled writes and wait for this submission, not future work.
        let submission = self.queue.submit([]);
        let poll = wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(timeout),
        };
        match self.device.poll(poll) {
            Ok(status) => status.wait_finished(),
            Err(_) => false,
        }
    }
}

/// Checks only the core WebGPU limits granted by the default device descriptor.
/// Unknown names (including wgpu-specific limits) are not supported.
///
/// # Safety
/// For non-null names of accepted length, `name` must point to `length` readable
/// bytes in one allocation, which must not be modified during this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_default_limit_supports(
    name: *const u8,
    length: usize,
    required: u64,
) -> bool {
    const MAX_NAME_LENGTH: usize = b"maxDynamicUniformBuffersPerPipelineLayout".len();
    if name.is_null() || length == 0 || length > MAX_NAME_LENGTH {
        return false;
    }
    let name = unsafe { std::slice::from_raw_parts(name, length) };
    default_limit_supports(name, required)
}

fn default_limit_supports(name: &[u8], required: u64) -> bool {
    let limits = wgpu::Limits::default();
    let maximum = match name {
        b"minUniformBufferOffsetAlignment" => {
            return required >= u64::from(limits.min_uniform_buffer_offset_alignment);
        }
        b"minStorageBufferOffsetAlignment" => {
            return required >= u64::from(limits.min_storage_buffer_offset_alignment);
        }
        b"maxTextureDimension1D" => u64::from(limits.max_texture_dimension_1d),
        b"maxTextureDimension2D" => u64::from(limits.max_texture_dimension_2d),
        b"maxTextureDimension3D" => u64::from(limits.max_texture_dimension_3d),
        b"maxTextureArrayLayers" => u64::from(limits.max_texture_array_layers),
        b"maxBindGroups" => u64::from(limits.max_bind_groups),
        b"maxBindGroupsPlusVertexBuffers" => u64::from(limits.max_bind_groups_plus_vertex_buffers),
        b"maxBindingsPerBindGroup" => u64::from(limits.max_bindings_per_bind_group),
        b"maxDynamicUniformBuffersPerPipelineLayout" => {
            u64::from(limits.max_dynamic_uniform_buffers_per_pipeline_layout)
        }
        b"maxDynamicStorageBuffersPerPipelineLayout" => {
            u64::from(limits.max_dynamic_storage_buffers_per_pipeline_layout)
        }
        b"maxSampledTexturesPerShaderStage" => {
            u64::from(limits.max_sampled_textures_per_shader_stage)
        }
        b"maxSamplersPerShaderStage" => u64::from(limits.max_samplers_per_shader_stage),
        b"maxStorageBuffersPerShaderStage"
        | b"maxStorageBuffersInVertexStage"
        | b"maxStorageBuffersInFragmentStage" => {
            u64::from(limits.max_storage_buffers_per_shader_stage)
        }
        b"maxStorageTexturesPerShaderStage"
        | b"maxStorageTexturesInVertexStage"
        | b"maxStorageTexturesInFragmentStage" => {
            u64::from(limits.max_storage_textures_per_shader_stage)
        }
        b"maxUniformBuffersPerShaderStage" => {
            u64::from(limits.max_uniform_buffers_per_shader_stage)
        }
        b"maxUniformBufferBindingSize" => limits.max_uniform_buffer_binding_size,
        b"maxStorageBufferBindingSize" => limits.max_storage_buffer_binding_size,
        b"maxVertexBuffers" => u64::from(limits.max_vertex_buffers),
        b"maxBufferSize" => limits.max_buffer_size,
        b"maxVertexAttributes" => u64::from(limits.max_vertex_attributes),
        b"maxVertexBufferArrayStride" => u64::from(limits.max_vertex_buffer_array_stride),
        b"maxInterStageShaderVariables" => u64::from(limits.max_inter_stage_shader_variables),
        b"maxColorAttachments" => u64::from(limits.max_color_attachments),
        b"maxColorAttachmentBytesPerSample" => {
            u64::from(limits.max_color_attachment_bytes_per_sample)
        }
        b"maxComputeWorkgroupStorageSize" => u64::from(limits.max_compute_workgroup_storage_size),
        b"maxComputeInvocationsPerWorkgroup" => {
            u64::from(limits.max_compute_invocations_per_workgroup)
        }
        b"maxComputeWorkgroupSizeX" => u64::from(limits.max_compute_workgroup_size_x),
        b"maxComputeWorkgroupSizeY" => u64::from(limits.max_compute_workgroup_size_y),
        b"maxComputeWorkgroupSizeZ" => u64::from(limits.max_compute_workgroup_size_z),
        b"maxComputeWorkgroupsPerDimension" => {
            u64::from(limits.max_compute_workgroups_per_dimension)
        }
        _ => return false,
    };
    required <= maximum
}

/// Creates a device and queue on the supplied adapter with the default WebGPU
/// limits and no optional features. Returns null on failure.
///
/// # Safety
/// A non-null adapter must remain live throughout the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_device_create(
    adapter: *const NativeAdapter,
) -> *mut NativeDevice {
    let Some(adapter) = (unsafe { adapter.as_ref() }) else {
        return ptr::null_mut();
    };
    match catch_unwind(AssertUnwindSafe(|| NativeDevice::request(adapter))) {
        Ok(Ok(device)) => Box::into_raw(Box::new(device)),
        Ok(Err(_)) => ptr::null_mut(),
        Err(payload) => {
            std::mem::forget(payload);
            ptr::null_mut()
        }
    }
}

/// Returns the borrowed granted device limits, or null for a null handle.
/// Explicit device destruction does not invalidate this snapshot.
///
/// # Safety
/// A non-null handle must be live for this call and all uses of the returned pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_device_limits(
    device: *const NativeDevice,
) -> *const NativeLimits {
    match unsafe { device.as_ref() } {
        Some(device) => ptr::from_ref(&device.limits),
        None => ptr::null(),
    }
}

/// Submits a queue marker and waits up to timeout_ms for its completion.
/// Returns false if the device is null, polling fails, or the wait times out.
///
/// # Safety
/// A non-null device must remain live throughout the call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_device_wait_idle(
    device: *mut NativeDevice,
    timeout_ms: u32,
) -> bool {
    let Some(device) = (unsafe { device.as_ref() }) else {
        return false;
    };
    let timeout = Duration::from_millis(u64::from(timeout_ms));
    match catch_unwind(AssertUnwindSafe(|| device.wait_idle(timeout))) {
        Ok(completed) => completed,
        Err(payload) => {
            std::mem::forget(payload);
            false
        }
    }
}

/// Implements explicit WebGPU device destruction without freeing the handle.
///
/// # Safety
/// The pointer must be null or refer to a live device created by this ABI.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_device_mark_destroyed(device: *mut NativeDevice) {
    if let Some(handle) = unsafe { device.as_ref() } {
        if !handle.identity.mark_destroyed() {
            return;
        }
        if let Err(payload) = catch_unwind(AssertUnwindSafe(|| handle.device.destroy())) {
            eprintln!("wgpu device destruction failed");
            std::mem::forget(payload);
        }
    }
}

/// Releases both the device and the queue. A null handle is a no-op.
///
/// # Safety
/// A non-null handle must have come from create and must not have been destroyed.
/// No concurrent use is allowed during destruction.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_device_destroy(device: *mut NativeDevice) {
    if device.is_null() {
        return;
    }
    let destroy = AssertUnwindSafe(|| drop(unsafe { Box::from_raw(device) }));
    if let Err(payload) = catch_unwind(destroy) {
        std::mem::forget(payload);
    }
}

#[cfg(test)]
mod test_support;

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;

    fn supports_default_limit(name: &[u8], required: u64) -> bool {
        unsafe { wpe_webgpu_default_limit_supports(name.as_ptr(), name.len(), required) }
    }

    #[test]
    fn default_limit_query_recognizes_all_core_maximum_names() {
        let names = [
            "maxTextureDimension1D",
            "maxTextureDimension2D",
            "maxTextureDimension3D",
            "maxTextureArrayLayers",
            "maxBindGroups",
            "maxBindGroupsPlusVertexBuffers",
            "maxBindingsPerBindGroup",
            "maxDynamicUniformBuffersPerPipelineLayout",
            "maxDynamicStorageBuffersPerPipelineLayout",
            "maxSampledTexturesPerShaderStage",
            "maxSamplersPerShaderStage",
            "maxStorageBuffersPerShaderStage",
            "maxStorageTexturesPerShaderStage",
            "maxUniformBuffersPerShaderStage",
            "maxUniformBufferBindingSize",
            "maxStorageBufferBindingSize",
            "maxVertexBuffers",
            "maxBufferSize",
            "maxVertexAttributes",
            "maxVertexBufferArrayStride",
            "maxInterStageShaderVariables",
            "maxColorAttachments",
            "maxColorAttachmentBytesPerSample",
            "maxComputeWorkgroupStorageSize",
            "maxComputeInvocationsPerWorkgroup",
            "maxComputeWorkgroupSizeX",
            "maxComputeWorkgroupSizeY",
            "maxComputeWorkgroupSizeZ",
            "maxComputeWorkgroupsPerDimension",
            "maxStorageBuffersInVertexStage",
            "maxStorageBuffersInFragmentStage",
            "maxStorageTexturesInVertexStage",
            "maxStorageTexturesInFragmentStage",
        ];
        for name in names {
            assert!(supports_default_limit(name.as_bytes(), 0), "{name}");
            assert!(!supports_default_limit(name.as_bytes(), u64::MAX), "{name}");
        }
    }

    #[test]
    fn default_limit_query_maximum_boundaries_and_full_width_requests() {
        let limits = wgpu::Limits::default();
        let cases: &[(&[u8], u64)] = &[
            (b"maxBindGroups", u64::from(limits.max_bind_groups)),
            (b"maxBufferSize", limits.max_buffer_size),
            (
                b"maxUniformBufferBindingSize",
                limits.max_uniform_buffer_binding_size,
            ),
            (
                b"maxStorageBufferBindingSize",
                limits.max_storage_buffer_binding_size,
            ),
        ];
        for &(name, granted) in cases {
            assert!(supports_default_limit(name, granted - 1));
            assert!(supports_default_limit(name, granted));
            assert!(!supports_default_limit(name, granted + 1));
            assert!(!supports_default_limit(name, 1_u64 << 32));
        }
    }

    #[test]
    fn default_limit_query_alignment_boundaries_are_reversed() {
        let limits = wgpu::Limits::default();
        let cases: &[(&[u8], u64)] = &[
            (
                b"minUniformBufferOffsetAlignment",
                u64::from(limits.min_uniform_buffer_offset_alignment),
            ),
            (
                b"minStorageBufferOffsetAlignment",
                u64::from(limits.min_storage_buffer_offset_alignment),
            ),
        ];
        for &(name, granted) in cases {
            assert!(!supports_default_limit(name, granted - 1));
            assert!(supports_default_limit(name, granted));
            assert!(supports_default_limit(name, granted + 1));
            assert!(supports_default_limit(name, u64::MAX));
        }
    }

    #[test]
    fn default_limit_query_rejects_malformed_or_unknown_names() {
        let invalid: &[&[u8]] = &[
            b"",
            b"MaxBindGroups",
            b"max_bind_groups",
            b"maxBindGroup",
            b"maxBindGroups\0",
            b"maxBindGroups ",
            b"maxBindGroups\xff",
            b"maxPushConstantSize",
        ];
        for name in invalid {
            assert!(!supports_default_limit(name, 0), "{name:?}");
            assert!(!supports_default_limit(name, u64::MAX), "{name:?}");
        }
        unsafe {
            assert!(!wpe_webgpu_default_limit_supports(ptr::null(), 0, 0));
            assert!(!wpe_webgpu_default_limit_supports(ptr::null(), 13, 0));
            assert!(!wpe_webgpu_default_limit_supports(
                b"x".as_ptr(),
                usize::MAX,
                0
            ));
        }
    }

    #[test]
    fn null_handles_are_safe() {
        unsafe {
            assert!(wpe_webgpu_adapter_name(ptr::null()).is_null());
            assert!(wpe_webgpu_adapter_limits(ptr::null()).is_null());
            wpe_webgpu_adapter_destroy(ptr::null_mut());
            assert!(wpe_webgpu_device_create(ptr::null()).is_null());
            assert!(wpe_webgpu_device_limits(ptr::null()).is_null());
            assert!(!wpe_webgpu_device_wait_idle(ptr::null_mut(), 1));
            wpe_webgpu_device_destroy(ptr::null_mut());
        }
    }

    #[test]
    fn fallback_and_unknown_preference_return_no_adapter() {
        assert!(wpe_webgpu_adapter_create(POWER_DEFAULT, true).is_null());
        assert!(wpe_webgpu_adapter_create(u32::MAX, false).is_null());
    }

    #[test]
    fn discovers_physical_vulkan_adapter() {
        let handle = wpe_webgpu_adapter_create(POWER_HIGH, false);
        assert!(!handle.is_null(), "no physical Vulkan GPU found");
        // Own the handle even if an assertion fails.
        let adapter = unsafe { Box::from_raw(handle) };
        let handle = ptr::from_ref(adapter.as_ref());
        let info = adapter.adapter.get_info();
        assert_eq!(info.backend, wgpu::Backend::Vulkan);
        assert!(matches!(
            info.device_type,
            wgpu::DeviceType::DiscreteGpu | wgpu::DeviceType::IntegratedGpu
        ));
        let name = unsafe { wpe_webgpu_adapter_name(handle) };
        assert_eq!(name, unsafe { wpe_webgpu_adapter_name(handle) });
        assert_eq!(unsafe { CStr::from_ptr(name) }.to_str().unwrap(), info.name);
        let limits = unsafe { wpe_webgpu_adapter_limits(handle).as_ref() }.unwrap();
        let actual_limits = adapter.adapter.limits();
        assert_eq!(
            limits.max_texture_dimension_2d,
            actual_limits.max_texture_dimension_2d
        );
        assert_eq!(limits.max_buffer_size, actual_limits.max_buffer_size);
        assert_eq!(
            limits.max_inter_stage_shader_variables,
            actual_limits.max_inter_stage_shader_variables
        );
        println!("Vulkan adapter: {} ({:?})", info.name, info.device_type);
        // Transfer the owning handle back to the C ABI for destruction.
        unsafe { wpe_webgpu_adapter_destroy(Box::into_raw(adapter)) };
    }

    #[test]
    fn device_limits_report_granted_defaults_and_outlive_adapter() {
        let adapter = wpe_webgpu_adapter_create(POWER_HIGH, false);
        assert!(!adapter.is_null(), "no physical Vulkan GPU found");
        let adapter = unsafe { Box::from_raw(adapter) };
        let adapter_handle = ptr::from_ref(adapter.as_ref());
        let device = unsafe { wpe_webgpu_device_create(adapter_handle) };
        assert!(!device.is_null(), "could not create default Vulkan device");
        let device = unsafe { Box::from_raw(device) };
        let device_handle = ptr::from_ref(device.as_ref());
        let flags = adapter.adapter.get_downlevel_capabilities().flags;
        let adapter_limits = unsafe { &*wpe_webgpu_adapter_limits(adapter_handle) };
        assert_eq!(
            adapter_limits,
            &NativeLimits::from_limits(adapter.adapter.limits(), flags)
        );

        let granted = device.device.limits();
        assert_eq!(granted, wgpu::Limits::default());
        let expected = NativeLimits::from_limits(granted, flags);
        let snapshot = unsafe { wpe_webgpu_device_limits(device_handle) };
        assert!(!snapshot.is_null());
        assert_eq!(unsafe { &*snapshot }, &expected);
        assert!(expected.max_buffer_size <= adapter_limits.max_buffer_size);
        assert!(expected.max_texture_dimension_2d <= adapter_limits.max_texture_dimension_2d);
        println!(
            "Adapter/device max buffer size: {}/{}",
            adapter_limits.max_buffer_size, expected.max_buffer_size
        );

        unsafe { wpe_webgpu_adapter_destroy(Box::into_raw(adapter)) };
        assert_eq!(unsafe { wpe_webgpu_device_limits(device_handle) }, snapshot);
        assert_eq!(unsafe { &*snapshot }, &expected);
        unsafe { wpe_webgpu_device_mark_destroyed(device_handle.cast_mut()) };
        assert_eq!(unsafe { wpe_webgpu_device_limits(device_handle) }, snapshot);
        assert_eq!(unsafe { &*snapshot }, &expected);
        unsafe { wpe_webgpu_device_destroy(Box::into_raw(device)) };
    }

    #[test]
    fn creates_default_device_and_completes_real_buffer_copy() {
        const TIMEOUT_MS: u32 = 5_000;
        const DATA: [u8; 8] = [41, 8, 19, 61, 10, 20, 30, 40];
        let adapter = wpe_webgpu_adapter_create(POWER_HIGH, false);
        assert!(!adapter.is_null(), "no physical Vulkan GPU found");
        let adapter = unsafe { Box::from_raw(adapter) };
        let device = unsafe { wpe_webgpu_device_create(ptr::from_ref(adapter.as_ref())) };
        assert!(!device.is_null(), "could not create default Vulkan device");
        let device = unsafe { Box::from_raw(device) };
        assert_eq!(device.device.adapter_info(), adapter.adapter.get_info());
        assert_eq!(device.device.features(), wgpu::Features::empty());
        assert_eq!(device.device.limits(), wgpu::Limits::default());
        println!("Default device: {}", device.device.adapter_info().name);
        unsafe { wpe_webgpu_adapter_destroy(Box::into_raw(adapter)) };

        let size = DATA.len() as u64;
        let source = device.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let destination = device.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        device.queue.write_buffer(&source, 0, &DATA);
        let mut encoder = device.device.create_command_encoder(&Default::default());
        encoder.copy_buffer_to_buffer(&source, 0, &destination, 0, size);
        device.queue.submit([encoder.finish()]);

        let (sender, receiver) = std::sync::mpsc::channel();
        destination
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                sender.send(result).expect("map result receiver dropped");
            });
        let handle = Box::into_raw(device);
        let completed = unsafe { wpe_webgpu_device_wait_idle(handle, TIMEOUT_MS) };
        let device = unsafe { Box::from_raw(handle) };
        assert!(completed, "GPU submission did not complete");
        receiver
            .try_recv()
            .expect("map callback missing")
            .expect("map failed");
        let mapped = destination
            .slice(..)
            .get_mapped_range()
            .expect("readback range unavailable");
        assert_eq!(&*mapped, &DATA);
        drop(mapped);
        destination.unmap();
        drop(destination);
        drop(source);
        let (lost, reason) = std::sync::mpsc::channel();
        device.device.set_device_lost_callback(move |value, _| {
            lost.send(value).expect("device-lost receiver dropped");
        });
        let handle = Box::into_raw(device);
        unsafe { wpe_webgpu_device_mark_destroyed(handle) };
        let device = unsafe { Box::from_raw(handle) };
        let _ = device.device.poll(wgpu::PollType::Poll);
        assert_eq!(
            reason.recv_timeout(Duration::from_secs(2)).unwrap(),
            wgpu::DeviceLostReason::Destroyed
        );
        unsafe { wpe_webgpu_device_destroy(Box::into_raw(device)) };
    }
}
