use super::{DeviceIdentity, NativeDevice};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;

const ADDRESS_CLAMP_TO_EDGE: u32 = 1;
const ADDRESS_REPEAT: u32 = 2;
const ADDRESS_MIRROR_REPEAT: u32 = 3;
const FILTER_NEAREST: u32 = 1;
const FILTER_LINEAR: u32 = 2;
const COMPARE_NONE: u32 = 0;
const COMPARE_NEVER: u32 = 1;
const COMPARE_LESS: u32 = 2;
const COMPARE_EQUAL: u32 = 3;
const COMPARE_LESS_EQUAL: u32 = 4;
const COMPARE_GREATER: u32 = 5;
const COMPARE_NOT_EQUAL: u32 = 6;
const COMPARE_GREATER_EQUAL: u32 = 7;
const COMPARE_ALWAYS: u32 = 8;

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

fn address_mode(value: u32) -> Option<wgpu::AddressMode> {
    match value {
        ADDRESS_CLAMP_TO_EDGE => Some(wgpu::AddressMode::ClampToEdge),
        ADDRESS_REPEAT => Some(wgpu::AddressMode::Repeat),
        ADDRESS_MIRROR_REPEAT => Some(wgpu::AddressMode::MirrorRepeat),
        _ => None,
    }
}

fn filter_mode(value: u32) -> Option<wgpu::FilterMode> {
    match value {
        FILTER_NEAREST => Some(wgpu::FilterMode::Nearest),
        FILTER_LINEAR => Some(wgpu::FilterMode::Linear),
        _ => None,
    }
}

fn mipmap_filter_mode(value: u32) -> Option<wgpu::MipmapFilterMode> {
    match value {
        FILTER_NEAREST => Some(wgpu::MipmapFilterMode::Nearest),
        FILTER_LINEAR => Some(wgpu::MipmapFilterMode::Linear),
        _ => None,
    }
}

fn compare_function(value: u32) -> Option<Option<wgpu::CompareFunction>> {
    let compare = match value {
        COMPARE_NONE => return Some(None),
        COMPARE_NEVER => wgpu::CompareFunction::Never,
        COMPARE_LESS => wgpu::CompareFunction::Less,
        COMPARE_EQUAL => wgpu::CompareFunction::Equal,
        COMPARE_LESS_EQUAL => wgpu::CompareFunction::LessEqual,
        COMPARE_GREATER => wgpu::CompareFunction::Greater,
        COMPARE_NOT_EQUAL => wgpu::CompareFunction::NotEqual,
        COMPARE_GREATER_EQUAL => wgpu::CompareFunction::GreaterEqual,
        COMPARE_ALWAYS => wgpu::CompareFunction::Always,
        _ => return None,
    };
    Some(Some(compare))
}

impl NativeSamplerDescriptor {
    fn native_descriptor(&self) -> Option<wgpu::SamplerDescriptor<'static>> {
        // wgpu checks the ordering, sign and anisotropy/filter constraints,
        // but not non-finite LOD values. Reject those before reaching the GPU.
        if !self.lod_min_clamp.is_finite() || !self.lod_max_clamp.is_finite() {
            return None;
        }
        Some(wgpu::SamplerDescriptor {
            label: None,
            address_mode_u: address_mode(self.address_mode_u)?,
            address_mode_v: address_mode(self.address_mode_v)?,
            address_mode_w: address_mode(self.address_mode_w)?,
            mag_filter: filter_mode(self.mag_filter)?,
            min_filter: filter_mode(self.min_filter)?,
            mipmap_filter: mipmap_filter_mode(self.mipmap_filter)?,
            lod_min_clamp: self.lod_min_clamp,
            lod_max_clamp: self.lod_max_clamp,
            compare: compare_function(self.compare)?,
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

fn poll_live_device(device: &NativeDevice) -> bool {
    if !device.identity.is_live() {
        return false;
    }
    if let Err(error) = device.device.poll(wgpu::PollType::Poll) {
        eprintln!("WPE WebGPU sampler: device poll failed: {error}");
        return false;
    }
    device.identity.is_live()
}

fn create_sampler(
    device: &wgpu::Device,
    descriptor: &wgpu::SamplerDescriptor<'_>,
) -> Option<wgpu::Sampler> {
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let allocation = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let sampler = device.create_sampler(descriptor);
    let mut succeeded = true;
    for error in [validation.pop(), allocation.pop(), internal.pop()] {
        if let Some(error) = pollster::block_on(error) {
            eprintln!("WPE WebGPU sampler: {error}");
            succeeded = false;
        }
    }
    succeeded.then_some(sampler)
}

impl NativeSampler {
    fn create(device: &NativeDevice, descriptor: &NativeSamplerDescriptor) -> Option<Self> {
        if !poll_live_device(device) {
            return None;
        }
        let descriptor = descriptor.native_descriptor()?;
        let sampler = create_sampler(&device.device, &descriptor)?;
        if !poll_live_device(device) {
            return None;
        }
        Some(Self {
            sampler,
            identity: device.identity.clone(),
        })
    }

    pub(crate) fn for_device(&self, identity: &DeviceIdentity) -> Option<&wgpu::Sampler> {
        self.identity
            .same_live_device(identity)
            .then_some(&self.sampler)
    }
}

fn ffi<T>(default: T, operation: impl FnOnce() -> T) -> T {
    match catch_unwind(AssertUnwindSafe(operation)) {
        Ok(result) => result,
        Err(payload) => {
            eprintln!("WPE WebGPU sampler: native operation panicked");
            std::mem::forget(payload);
            default
        }
    }
}

/// # Safety
/// Non-null pointers must refer to live device and descriptor objects for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_sampler_create(
    device: *const NativeDevice,
    descriptor: *const NativeSamplerDescriptor,
) -> *mut NativeSampler {
    ffi(ptr::null_mut(), || {
        let (Some(device), Some(descriptor)) =
            (unsafe { device.as_ref() }, unsafe { descriptor.as_ref() })
        else {
            return ptr::null_mut();
        };
        match NativeSampler::create(device, descriptor) {
            Some(sampler) => Box::into_raw(Box::new(sampler)),
            None => ptr::null_mut(),
        }
    })
}

/// # Safety
/// Non-null pointers must refer to live handles for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_sampler_is_for_device(
    sampler: *const NativeSampler,
    device: *const NativeDevice,
) -> bool {
    ffi(false, || {
        let (Some(sampler), Some(device)) =
            (unsafe { sampler.as_ref() }, unsafe { device.as_ref() })
        else {
            return false;
        };
        poll_live_device(device) && sampler.for_device(&device.identity).is_some()
    })
}

/// # Safety
/// A non-null sampler must be an owning handle, never released or used concurrently.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_sampler_release(sampler: *mut NativeSampler) {
    if !sampler.is_null() {
        ffi((), || drop(unsafe { Box::from_raw(sampler) }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{POWER_HIGH, discover_hardware_adapter, wpe_webgpu_device_mark_destroyed};
    use wgpu::SamplerBindingType::{Comparison, Filtering, NonFiltering};

    const DEFAULT: NativeSamplerDescriptor = NativeSamplerDescriptor {
        address_mode_u: ADDRESS_CLAMP_TO_EDGE,
        address_mode_v: ADDRESS_CLAMP_TO_EDGE,
        address_mode_w: ADDRESS_CLAMP_TO_EDGE,
        mag_filter: FILTER_NEAREST,
        min_filter: FILTER_NEAREST,
        mipmap_filter: FILTER_NEAREST,
        lod_min_clamp: 0.0,
        lod_max_clamp: 32.0,
        compare: COMPARE_NONE,
        max_anisotropy: 1,
    };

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
        assert!(unsafe { wpe_webgpu_sampler_is_for_device(handle, device) });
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
        assert_binding_compatibility(&device, DEFAULT, [true, true, false]);
        let filtering = NativeSamplerDescriptor {
            address_mode_u: ADDRESS_REPEAT,
            address_mode_v: ADDRESS_MIRROR_REPEAT,
            mag_filter: FILTER_LINEAR,
            min_filter: FILTER_LINEAR,
            mipmap_filter: FILTER_LINEAR,
            lod_min_clamp: 1.0,
            lod_max_clamp: 8.0,
            max_anisotropy: 4,
            ..DEFAULT
        };
        assert_binding_compatibility(&device, filtering, [false, true, false]);
        let comparison = NativeSamplerDescriptor {
            compare: COMPARE_LESS,
            ..DEFAULT
        };
        assert_binding_compatibility(&device, comparison, [false, false, true]);
    }

    #[test]
    fn rejects_invalid_descriptors_and_null_inputs() {
        let device = hardware_device();
        let invalid = [
            NativeSamplerDescriptor {
                address_mode_u: 0,
                ..DEFAULT
            },
            NativeSamplerDescriptor {
                address_mode_v: u32::MAX,
                ..DEFAULT
            },
            NativeSamplerDescriptor {
                address_mode_w: 0,
                ..DEFAULT
            },
            NativeSamplerDescriptor {
                mag_filter: 0,
                ..DEFAULT
            },
            NativeSamplerDescriptor {
                min_filter: 0,
                ..DEFAULT
            },
            NativeSamplerDescriptor {
                mipmap_filter: 0,
                ..DEFAULT
            },
            NativeSamplerDescriptor {
                compare: u32::MAX,
                ..DEFAULT
            },
            NativeSamplerDescriptor {
                lod_min_clamp: f32::NAN,
                ..DEFAULT
            },
            NativeSamplerDescriptor {
                lod_max_clamp: f32::INFINITY,
                ..DEFAULT
            },
            NativeSamplerDescriptor {
                lod_min_clamp: -1.0,
                ..DEFAULT
            },
            NativeSamplerDescriptor {
                lod_max_clamp: -1.0,
                ..DEFAULT
            },
            NativeSamplerDescriptor {
                lod_min_clamp: 33.0,
                ..DEFAULT
            },
            NativeSamplerDescriptor {
                max_anisotropy: 0,
                ..DEFAULT
            },
            NativeSamplerDescriptor {
                max_anisotropy: 2,
                ..DEFAULT
            },
            NativeSamplerDescriptor {
                max_anisotropy: 2,
                min_filter: FILTER_LINEAR,
                mag_filter: FILTER_LINEAR,
                ..DEFAULT
            },
        ];
        for descriptor in invalid {
            assert!(unsafe { wpe_webgpu_sampler_create(&device, &descriptor) }.is_null());
        }
        assert!(unsafe { wpe_webgpu_sampler_create(ptr::null(), &DEFAULT) }.is_null());
        assert!(unsafe { wpe_webgpu_sampler_create(&device, ptr::null()) }.is_null());
        assert!(!unsafe { wpe_webgpu_sampler_is_for_device(ptr::null(), &device) });
        unsafe { wpe_webgpu_sampler_release(ptr::null_mut()) };
        assert_binding_compatibility(&device, DEFAULT, [true, true, false]);
    }

    #[test]
    fn rejects_a_foreign_or_lost_device_and_releases_after_loss() {
        let mut device = hardware_device();
        let foreign = hardware_device();
        let handle = unsafe { wpe_webgpu_sampler_create(&device, &DEFAULT) };
        assert!(!handle.is_null());
        assert!(!unsafe { wpe_webgpu_sampler_is_for_device(handle, &foreign) });
        assert!(!unsafe { wpe_webgpu_sampler_is_for_device(handle, ptr::null()) });
        assert!(unsafe { &*handle }.for_device(&foreign.identity).is_none());
        unsafe { wpe_webgpu_device_mark_destroyed(&mut device) };
        assert!(!unsafe { wpe_webgpu_sampler_is_for_device(handle, &device) });
        assert!(unsafe { &*handle }.for_device(&device.identity).is_none());
        assert!(unsafe { wpe_webgpu_sampler_create(&device, &DEFAULT) }.is_null());
        drop(device);
        unsafe { wpe_webgpu_sampler_release(handle) };
    }

    #[test]
    fn rejects_loss_reported_by_wgpu() {
        let device = hardware_device();
        let handle = unsafe { wpe_webgpu_sampler_create(&device, &DEFAULT) };
        assert!(!handle.is_null());
        device.device.destroy();
        assert!(!unsafe { wpe_webgpu_sampler_is_for_device(handle, &device) });
        assert!(unsafe { wpe_webgpu_sampler_create(&device, &DEFAULT) }.is_null());
        unsafe { wpe_webgpu_sampler_release(handle) };
    }
}
