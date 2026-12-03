use std::ffi::{CString, c_char};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;

/// Opaque owning handle. The adapter is dropped before its instance.
pub struct NativeAdapter {
    name: CString,
    limits: NativeLimits,
    _adapter: wgpu::Adapter,
    _instance: wgpu::Instance,
}

/// Layout matches wpe_webgpu_limits in the public C header.
#[repr(C)]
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
        let limits = adapter.limits();
        let flags = adapter.get_downlevel_capabilities().flags;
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
        _adapter: adapter,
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CStr;

    #[test]
    fn null_handles_are_safe() {
        unsafe {
            assert!(wpe_webgpu_adapter_name(ptr::null()).is_null());
            assert!(wpe_webgpu_adapter_limits(ptr::null()).is_null());
            wpe_webgpu_adapter_destroy(ptr::null_mut());
        }
    }

    #[test]
    fn fallback_and_unknown_preference_return_no_adapter() {
        assert!(wpe_webgpu_adapter_create(POWER_DEFAULT, true).is_null());
        assert!(wpe_webgpu_adapter_create(u32::MAX, false).is_null());
    }

    #[test]
    fn discovers_physical_vulkan_adapter_and_requests_device() {
        let handle = wpe_webgpu_adapter_create(POWER_HIGH, false);
        assert!(!handle.is_null(), "no physical Vulkan GPU found");
        // Own the handle even if an assertion fails.
        let adapter = unsafe { Box::from_raw(handle) };
        let handle = ptr::from_ref(adapter.as_ref());
        let info = adapter._adapter.get_info();
        assert_eq!(info.backend, wgpu::Backend::Vulkan);
        assert!(matches!(
            info.device_type,
            wgpu::DeviceType::DiscreteGpu | wgpu::DeviceType::IntegratedGpu
        ));
        let name = unsafe { wpe_webgpu_adapter_name(handle) };
        assert_eq!(name, unsafe { wpe_webgpu_adapter_name(handle) });
        assert_eq!(unsafe { CStr::from_ptr(name) }.to_str().unwrap(), info.name);
        let limits = unsafe { wpe_webgpu_adapter_limits(handle).as_ref() }.unwrap();
        let actual_limits = adapter._adapter.limits();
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
        let (_device, _queue) = pollster::block_on(
            adapter
                ._adapter
                .request_device(&wgpu::DeviceDescriptor::default()),
        )
        .expect("physical Vulkan GPU could not create a device");
        println!("Device and queue acquired");
        // Transfer the owning handle back to the C ABI for destruction.
        unsafe { wpe_webgpu_adapter_destroy(Box::into_raw(adapter)) };
    }
}
