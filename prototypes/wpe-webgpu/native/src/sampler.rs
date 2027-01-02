use super::enums::{
    ADDRESS_MODES, COMPARE_FUNCTIONS, FILTER_MODES, MIPMAP_FILTER_MODES, decode, decode_optional,
};
use super::guard::{create, ffi_handle, release};
use super::{DeviceIdentity, NativeDevice};

/// Layout matches wpe_webgpu_sampler_descriptor in the C header.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct NativeSamplerDescriptor {
    pub(crate) address_mode_u: u32,
    pub(crate) address_mode_v: u32,
    pub(crate) address_mode_w: u32,
    pub(crate) mag_filter: u32,
    pub(crate) min_filter: u32,
    pub(crate) mipmap_filter: u32,
    pub(crate) lod_min_clamp: f32,
    pub(crate) lod_max_clamp: f32,
    pub(crate) compare: u32,
    pub(crate) max_anisotropy: u16,
}

impl NativeSamplerDescriptor {
    fn resolve(&self) -> Option<wgpu::SamplerDescriptor<'static>> {
        Some(wgpu::SamplerDescriptor {
            label: None,
            address_mode_u: decode(ADDRESS_MODES, self.address_mode_u)?,
            address_mode_v: decode(ADDRESS_MODES, self.address_mode_v)?,
            address_mode_w: decode(ADDRESS_MODES, self.address_mode_w)?,
            mag_filter: decode(FILTER_MODES, self.mag_filter)?,
            min_filter: decode(FILTER_MODES, self.min_filter)?,
            mipmap_filter: decode(MIPMAP_FILTER_MODES, self.mipmap_filter)?,
            lod_min_clamp: self.lod_min_clamp,
            lod_max_clamp: self.lod_max_clamp,
            compare: decode_optional(COMPARE_FUNCTIONS, self.compare)?,
            anisotropy_clamp: self.max_anisotropy,
            border_color: None,
        })
    }
}

/// Owns a real wgpu sampler and retains the originating device identity.
pub struct NativeSampler {
    sampler: wgpu::Sampler,
    identity: DeviceIdentity,
}

impl NativeSampler {
    pub(crate) fn for_device(&self, identity: &DeviceIdentity) -> Option<&wgpu::Sampler> {
        self.identity.owned(identity, &self.sampler)
    }
}

/// # Safety
/// Non-null pointers must refer to live device and descriptor objects for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_sampler_create(
    device: *const NativeDevice,
    descriptor: *const NativeSamplerDescriptor,
) -> *mut NativeSampler {
    ffi_handle(|| {
        let device = unsafe { device.as_ref() }?;
        let descriptor = unsafe { descriptor.as_ref() }?.resolve()?;
        Some(NativeSampler {
            sampler: create(device, || device.device.create_sampler(&descriptor))?,
            identity: device.identity.clone(),
        })
    })
}

/// # Safety
/// A non-null sampler must be an owning handle, never released or used concurrently.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_sampler_release(sampler: *mut NativeSampler) {
    unsafe { release(sampler) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::enums::ABSENT;
    use crate::test_support::ordinal;
    use crate::{POWER_HIGH, discover_hardware_adapter, wpe_webgpu_device_mark_destroyed};
    use std::ptr;
    use wgpu::SamplerBindingType::{Comparison, Filtering, NonFiltering};

    fn descriptor() -> NativeSamplerDescriptor {
        let clamp = ordinal(ADDRESS_MODES, wgpu::AddressMode::ClampToEdge);
        let nearest = ordinal(FILTER_MODES, wgpu::FilterMode::Nearest);
        NativeSamplerDescriptor {
            address_mode_u: clamp,
            address_mode_v: clamp,
            address_mode_w: clamp,
            mag_filter: nearest,
            min_filter: nearest,
            mipmap_filter: ordinal(MIPMAP_FILTER_MODES, wgpu::MipmapFilterMode::Nearest),
            lod_min_clamp: 0.0,
            lod_max_clamp: 32.0,
            compare: ABSENT,
            max_anisotropy: 1,
        }
    }

    fn hardware_device() -> NativeDevice {
        let adapter =
            discover_hardware_adapter(POWER_HIGH).expect("physical Vulkan adapter unavailable");
        let device = NativeDevice::request(&adapter).expect("could not request Vulkan device");
        println!("Sampler test GPU: {}", device.device.adapter_info().name);
        device
    }

    fn bind(
        device: &NativeDevice,
        sampler: &wgpu::Sampler,
        kind: wgpu::SamplerBindingType,
    ) -> bool {
        let layout = device
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: None,
                entries: &[wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(kind),
                    count: None,
                }],
            });
        let validation = device
            .device
            .push_error_scope(wgpu::ErrorFilter::Validation);
        let group = device.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Sampler(sampler),
            }],
        });
        let valid = pollster::block_on(validation.pop()).is_none();
        drop(group);
        valid
    }

    fn assert_binding_compatibility(
        device: &NativeDevice,
        descriptor: NativeSamplerDescriptor,
        expected: [bool; 3],
    ) {
        let handle = unsafe { wpe_webgpu_sampler_create(device, &descriptor) };
        assert!(!handle.is_null());
        let native = unsafe { &*handle }.for_device(&device.identity).unwrap();
        for (kind, accepted) in [NonFiltering, Filtering, Comparison]
            .into_iter()
            .zip(expected)
        {
            assert_eq!(bind(device, native, kind), accepted, "{kind:?}");
        }
        unsafe { wpe_webgpu_sampler_release(handle) };
    }

    #[test]
    fn default_filtering_and_comparison_bind_to_real_layouts() {
        let device = hardware_device();
        assert_binding_compatibility(&device, descriptor(), [true, true, false]);
        let filtering = NativeSamplerDescriptor {
            address_mode_u: ordinal(ADDRESS_MODES, wgpu::AddressMode::Repeat),
            address_mode_v: ordinal(ADDRESS_MODES, wgpu::AddressMode::MirrorRepeat),
            mag_filter: ordinal(FILTER_MODES, wgpu::FilterMode::Linear),
            min_filter: ordinal(FILTER_MODES, wgpu::FilterMode::Linear),
            mipmap_filter: ordinal(MIPMAP_FILTER_MODES, wgpu::MipmapFilterMode::Linear),
            lod_min_clamp: 1.0,
            lod_max_clamp: 8.0,
            max_anisotropy: 4,
            ..descriptor()
        };
        assert_binding_compatibility(&device, filtering, [false, true, false]);
        let comparison = NativeSamplerDescriptor {
            compare: ordinal(COMPARE_FUNCTIONS, wgpu::CompareFunction::Less),
            ..descriptor()
        };
        assert_binding_compatibility(&device, comparison, [false, false, true]);
    }

    #[test]
    fn rejects_invalid_descriptors_and_null_inputs() {
        let device = hardware_device();
        let invalid = [
            NativeSamplerDescriptor {
                address_mode_u: ABSENT,
                ..descriptor()
            },
            NativeSamplerDescriptor {
                address_mode_w: ABSENT,
                ..descriptor()
            },
            NativeSamplerDescriptor {
                mag_filter: ABSENT,
                ..descriptor()
            },
            NativeSamplerDescriptor {
                min_filter: ABSENT,
                ..descriptor()
            },
            NativeSamplerDescriptor {
                mipmap_filter: ABSENT,
                ..descriptor()
            },
            NativeSamplerDescriptor {
                compare: 99,
                ..descriptor()
            },
            NativeSamplerDescriptor {
                lod_min_clamp: f32::NAN,
                ..descriptor()
            },
            NativeSamplerDescriptor {
                lod_max_clamp: f32::INFINITY,
                ..descriptor()
            },
            NativeSamplerDescriptor {
                lod_min_clamp: -1.0,
                ..descriptor()
            },
            NativeSamplerDescriptor {
                lod_max_clamp: -1.0,
                ..descriptor()
            },
            NativeSamplerDescriptor {
                lod_min_clamp: 33.0,
                ..descriptor()
            },
            NativeSamplerDescriptor {
                max_anisotropy: 0,
                ..descriptor()
            },
            NativeSamplerDescriptor {
                max_anisotropy: 2,
                ..descriptor()
            },
            NativeSamplerDescriptor {
                max_anisotropy: 2,
                min_filter: ordinal(FILTER_MODES, wgpu::FilterMode::Linear),
                mag_filter: ordinal(FILTER_MODES, wgpu::FilterMode::Linear),
                ..descriptor()
            },
        ];
        for (index, descriptor) in invalid.iter().enumerate() {
            let handle = unsafe { wpe_webgpu_sampler_create(&device, descriptor) };
            assert!(handle.is_null(), "descriptor {index} was accepted");
        }
        assert!(unsafe { wpe_webgpu_sampler_create(ptr::null(), &descriptor()) }.is_null());
        assert!(unsafe { wpe_webgpu_sampler_create(&device, ptr::null()) }.is_null());
        unsafe { wpe_webgpu_sampler_release(ptr::null_mut()) };
        assert_binding_compatibility(&device, descriptor(), [true, true, false]);
    }

    #[test]
    fn rejects_a_foreign_or_lost_device_and_releases_after_loss() {
        let mut device = hardware_device();
        let foreign = hardware_device();
        let handle = unsafe { wpe_webgpu_sampler_create(&device, &descriptor()) };
        assert!(!handle.is_null());
        assert!(unsafe { &*handle }.for_device(&foreign.identity).is_none());
        unsafe { wpe_webgpu_device_mark_destroyed(&mut device) };
        assert!(unsafe { &*handle }.for_device(&device.identity).is_none());
        assert!(unsafe { wpe_webgpu_sampler_create(&device, &descriptor()) }.is_null());
        drop(device);
        unsafe { wpe_webgpu_sampler_release(handle) };
    }

    #[test]
    fn rejects_loss_reported_by_wgpu() {
        let device = hardware_device();
        let handle = unsafe { wpe_webgpu_sampler_create(&device, &descriptor()) };
        assert!(!handle.is_null());
        device.device.destroy();
        assert!(unsafe { wpe_webgpu_sampler_create(&device, &descriptor()) }.is_null());
        unsafe { wpe_webgpu_sampler_release(handle) };
    }
}
