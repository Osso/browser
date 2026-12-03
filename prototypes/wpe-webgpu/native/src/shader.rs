use super::{DeviceIdentity, NativeDevice};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;

const MESSAGE_ERROR: u32 = 1;
const MESSAGE_WARNING: u32 = 2;
const MESSAGE_INFO: u32 = 3;

pub struct NativeShaderModule {
    module: wgpu::ShaderModule,
    identity: DeviceIdentity,
    messages: Vec<ShaderMessage>,
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
struct ShaderLocation {
    line_number: u64,
    line_position: u64,
    offset: u64,
    length: u64,
}

impl ShaderLocation {
    fn from_utf8(source: &str, location: wgpu::SourceLocation) -> Option<Self> {
        let start = location.offset as usize;
        let end = start.checked_add(location.length as usize)?;
        let line_start = start.checked_sub(location.line_position.checked_sub(1)? as usize)?;
        let prefix = source.get(..start)?;
        let span = source.get(start..end)?;
        let line_prefix = source.get(line_start..start)?;
        Some(Self {
            line_number: u64::from(location.line_number),
            line_position: line_prefix.encode_utf16().count() as u64 + 1,
            offset: prefix.encode_utf16().count() as u64,
            length: span.encode_utf16().count() as u64,
        })
    }
}

struct ShaderMessage {
    text: String,
    kind: u32,
    location: ShaderLocation,
}

/// Layout matches wpe_webgpu_shader_message in the C header.
#[repr(C)]
pub struct NativeShaderMessage {
    text: *const u8,
    text_length: usize,
    kind: u32,
    line_number: u64,
    line_position: u64,
    offset: u64,
    length: u64,
}

impl ShaderMessage {
    fn from_compiler(source: &str, message: wgpu::CompilationMessage) -> Self {
        let kind = match message.message_type {
            wgpu::CompilationMessageType::Error => MESSAGE_ERROR,
            wgpu::CompilationMessageType::Warning => MESSAGE_WARNING,
            wgpu::CompilationMessageType::Info => MESSAGE_INFO,
        };
        let location = message
            .location
            .and_then(|location| ShaderLocation::from_utf8(source, location))
            .unwrap_or_default();
        Self {
            text: message.message,
            kind,
            location,
        }
    }

    fn as_abi(&self) -> NativeShaderMessage {
        NativeShaderMessage {
            text: self.text.as_ptr(),
            text_length: self.text.len(),
            kind: self.kind,
            line_number: self.location.line_number,
            line_position: self.location.line_position,
            offset: self.location.offset,
            length: self.location.length,
        }
    }
}

fn compile_wgsl(device: &wgpu::Device, source: &str) -> Option<wgpu::ShaderModule> {
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let allocation = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: None,
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let mut succeeded = true;
    for error in [validation.pop(), allocation.pop(), internal.pop()] {
        if let Some(error) = pollster::block_on(error) {
            eprintln!("WPE WebGPU shader: {error}");
            succeeded = false;
        }
    }
    succeeded.then_some(module)
}

// Device loss bypasses wgpu error scopes and compilation diagnostics.
// Poll the device to deliver pending loss notifications to the shared identity.
fn poll_live_device(device: &NativeDevice) -> bool {
    if !device.identity.is_live() {
        return false;
    }
    if let Err(error) = device.device.poll(wgpu::PollType::Poll) {
        eprintln!("WPE WebGPU shader: device poll failed: {error}");
        return false;
    }
    device.identity.is_live()
}

impl NativeShaderModule {
    fn create(device: &NativeDevice, source: &str) -> Option<Self> {
        if !poll_live_device(device) {
            return None;
        }
        let module = compile_wgsl(&device.device, source)?;
        let compilation = pollster::block_on(module.get_compilation_info());
        if compilation
            .messages
            .iter()
            .any(|message| message.message_type == wgpu::CompilationMessageType::Error)
        {
            return None;
        }
        let messages = compilation
            .messages
            .into_iter()
            .map(|message| ShaderMessage::from_compiler(source, message))
            .collect();
        let shader = Self {
            module,
            messages,
            identity: device.identity.clone(),
        };
        if !poll_live_device(device) {
            return None;
        }
        shader.for_device(&device.identity)?;
        Some(shader)
    }

    pub(crate) fn for_device(&self, identity: &DeviceIdentity) -> Option<&wgpu::ShaderModule> {
        self.identity
            .same_live_device(identity)
            .then_some(&self.module)
    }
}

unsafe fn source_utf8<'a>(source: *const u8, length: usize) -> Option<&'a str> {
    if source.is_null() || length > isize::MAX as usize {
        return None;
    }
    let bytes = unsafe { std::slice::from_raw_parts(source, length) };
    std::str::from_utf8(bytes).ok()
}

/// # Safety
/// Non-null device must be live; source must be readable for length bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_shader_module_create(
    device: *const NativeDevice,
    source: *const u8,
    length: usize,
) -> *mut NativeShaderModule {
    let operation = || {
        let device = unsafe { device.as_ref() }?;
        let source = unsafe { source_utf8(source, length) }?;
        let shader = NativeShaderModule::create(device, source)?;
        Some(Box::into_raw(Box::new(shader)))
    };
    match catch_unwind(AssertUnwindSafe(operation)) {
        Ok(result) => result.unwrap_or(ptr::null_mut()),
        Err(payload) => {
            eprintln!("WPE WebGPU shader: native creation panicked");
            std::mem::forget(payload);
            ptr::null_mut()
        }
    }
}

/// # Safety
/// A non-null shader must be live throughout this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_shader_module_message_count(
    shader: *const NativeShaderModule,
) -> usize {
    unsafe { shader.as_ref() }.map_or(0, |shader| shader.messages.len())
}

/// # Safety
/// Non-null shader must be live and out must be writable for one message.
/// Returned text is borrowed from shader until release.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_shader_module_message(
    shader: *const NativeShaderModule,
    index: usize,
    out: *mut NativeShaderMessage,
) -> bool {
    let Some(shader) = (unsafe { shader.as_ref() }) else {
        return false;
    };
    let Some(message) = shader.messages.get(index) else {
        return false;
    };
    if out.is_null() {
        return false;
    }
    unsafe { out.write(message.as_abi()) };
    true
}

/// # Safety
/// A non-null shader must be a live owning handle, never released or used concurrently.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_shader_module_release(shader: *mut NativeShaderModule) {
    if shader.is_null() {
        return;
    }
    let destroy = AssertUnwindSafe(|| drop(unsafe { Box::from_raw(shader) }));
    if let Err(payload) = catch_unwind(destroy) {
        eprintln!("WPE WebGPU shader: native release panicked");
        std::mem::forget(payload);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{POWER_HIGH, discover_hardware_adapter, wpe_webgpu_device_mark_destroyed};
    use std::mem::MaybeUninit;

    const VALID_WGSL: &str = "@compute @workgroup_size(1) fn main() {}";
    const INVALID_SYNTAX: &str = "@compute @workgroup_size(1) fn main( {}";
    const INVALID_TYPE: &str = "@compute @workgroup_size(1) fn main() { let value: u32 = true; }";

    fn hardware_device() -> NativeDevice {
        let adapter =
            discover_hardware_adapter(POWER_HIGH).expect("physical Vulkan adapter unavailable");
        let device = NativeDevice::request(&adapter).expect("could not request Vulkan device");
        println!("Shader test GPU: {}", device.device.adapter_info().name);
        device
    }

    fn create(device: &NativeDevice, source: &str) -> *mut NativeShaderModule {
        unsafe { wpe_webgpu_shader_module_create(device, source.as_ptr(), source.len()) }
    }

    #[test]
    fn accepts_valid_module_and_reports_real_diagnostics() {
        let device = hardware_device();
        let shader = create(&device, VALID_WGSL);
        assert!(!shader.is_null());
        let native = unsafe { &*shader }.for_device(&device.identity).unwrap();
        let compilation = pollster::block_on(native.get_compilation_info());
        let validation = device
            .device
            .push_error_scope(wgpu::ErrorFilter::Validation);
        let pipeline = device
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: None,
                layout: None,
                module: native,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            });
        assert!(pollster::block_on(validation.pop()).is_none());
        drop(pipeline);
        let count = unsafe { wpe_webgpu_shader_module_message_count(shader) };
        assert_eq!(count, compilation.messages.len());
        for (index, expected) in compilation.messages.into_iter().enumerate() {
            let mut output = MaybeUninit::uninit();
            assert!(unsafe {
                wpe_webgpu_shader_module_message(shader, index, output.as_mut_ptr())
            });
            let output = unsafe { output.assume_init() };
            let text = unsafe { std::slice::from_raw_parts(output.text, output.text_length) };
            assert_eq!(text, expected.message.as_bytes());
        }
        let mut output = MaybeUninit::uninit();
        assert!(!unsafe { wpe_webgpu_shader_module_message(shader, count, output.as_mut_ptr()) });
        unsafe { wpe_webgpu_shader_module_release(shader) };
    }

    #[test]
    fn rejects_invalid_wgsl_and_accepts_valid_wgsl_after_errors() {
        let device = hardware_device();
        assert!(create(&device, INVALID_SYNTAX).is_null());
        assert!(create(&device, INVALID_TYPE).is_null());
        let invalid_utf8 = [0xff];
        assert!(
            unsafe {
                wpe_webgpu_shader_module_create(&device, invalid_utf8.as_ptr(), invalid_utf8.len())
            }
            .is_null()
        );
        let shader = create(&device, VALID_WGSL);
        assert!(!shader.is_null());
        unsafe { wpe_webgpu_shader_module_release(shader) };
    }

    #[test]
    fn requires_live_owning_device() {
        let mut device = hardware_device();
        let other = hardware_device();
        let shader = create(&device, VALID_WGSL);
        assert!(!shader.is_null());
        let module = unsafe { &*shader };
        assert!(module.for_device(&device.identity).is_some());
        assert!(module.for_device(&other.identity).is_none());
        unsafe { wpe_webgpu_device_mark_destroyed(&mut device) };
        assert!(module.for_device(&device.identity).is_none());
        assert!(create(&device, VALID_WGSL).is_null());
        unsafe { wpe_webgpu_shader_module_release(shader) };
    }

    #[test]
    fn rejects_backend_destroyed_device() {
        let device = hardware_device();
        device.device.destroy();
        assert!(create(&device, VALID_WGSL).is_null());
    }

    #[test]
    fn null_arguments_are_safe() {
        unsafe {
            assert!(
                wpe_webgpu_shader_module_create(ptr::null(), VALID_WGSL.as_ptr(), VALID_WGSL.len())
                    .is_null()
            );
            assert_eq!(wpe_webgpu_shader_module_message_count(ptr::null()), 0);
            assert!(!wpe_webgpu_shader_module_message(
                ptr::null(),
                0,
                ptr::null_mut()
            ));
            wpe_webgpu_shader_module_release(ptr::null_mut());
        }
        let device = hardware_device();
        assert!(unsafe { wpe_webgpu_shader_module_create(&device, ptr::null(), 0) }.is_null());
    }

    #[test]
    fn converts_utf8_compiler_locations_to_utf16() {
        let source = "// é😀x\n";
        let location = wgpu::SourceLocation {
            line_number: 1,
            line_position: 6,
            offset: 5,
            length: 4,
        };
        assert_eq!(
            ShaderLocation::from_utf8(source, location),
            Some(ShaderLocation {
                line_number: 1,
                line_position: 5,
                offset: 4,
                length: 2,
            })
        );
    }
}
