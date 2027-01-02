//! The C boundary: no panic crosses it, and each rejected call leaves its reason
//! for `wpe_webgpu_last_error` on the same thread.

use crate::{DeviceIdentity, NativeDevice};
use std::any::Any;
use std::cell::RefCell;
use std::ffi::{CString, c_char};
use std::mem::size_of;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::ptr;

const VALIDATION: u32 = 1;
const OUT_OF_MEMORY: u32 = 2;
const INTERNAL: u32 = 3;

thread_local! {
    static LAST_ERROR: RefCell<Option<(u32, CString)>> = const { RefCell::new(None) };
}

fn set_last_error(kind: u32, message: String) {
    let message = CString::new(message.replace('\0', " ")).expect("NUL bytes were replaced");
    LAST_ERROR.with_borrow_mut(|error| *error = Some((kind, message)));
}

/// Record why a call is rejected.
pub(crate) fn reject<T>(message: impl Into<String>) -> Option<T> {
    set_last_error(VALIDATION, message.into());
    None
}

/// Run wgpu calls and record the error that wgpu reports for them.
pub(crate) fn scoped<T>(device: &wgpu::Device, operation: impl FnOnce() -> T) -> Option<T> {
    let internal = device.push_error_scope(wgpu::ErrorFilter::Internal);
    let allocation = device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);
    let validation = device.push_error_scope(wgpu::ErrorFilter::Validation);
    let result = operation();
    let mut succeeded = true;
    for (scope, kind) in [
        (internal, INTERNAL),
        (allocation, OUT_OF_MEMORY),
        (validation, VALIDATION),
    ]
    .into_iter()
    .rev()
    {
        if let Some(error) = pollster::block_on(scope.pop()) {
            set_last_error(kind, error.to_string());
            succeeded = false;
        }
    }
    succeeded.then_some(result)
}

/// Like `scoped`, for a device that can be lost while it creates an object.
/// Device loss bypasses error scopes, so it is polled before and after.
pub(crate) fn create<T>(device: &NativeDevice, operation: impl FnOnce() -> T) -> Option<T> {
    poll_live_device(device).then_some(())?;
    let result = scoped(&device.device, operation)?;
    poll_live_device(device).then_some(result)
}

pub(crate) fn poll_live_device(device: &NativeDevice) -> bool {
    if !device.identity.is_live() {
        return false;
    }
    if let Err(error) = device.device.poll(wgpu::PollType::Poll) {
        set_last_error(INTERNAL, format!("device poll failed: {error}"));
        return false;
    }
    device.identity.is_live()
}

fn panic_message(payload: &(dyn Any + Send)) -> &str {
    if let Some(message) = payload.downcast_ref::<String>() {
        return message;
    }
    payload
        .downcast_ref::<&str>()
        .copied()
        .unwrap_or("native operation panicked")
}

pub(crate) fn ffi<T>(default: T, operation: impl FnOnce() -> Option<T>) -> T {
    LAST_ERROR.with_borrow_mut(|error| *error = None);
    match catch_unwind(AssertUnwindSafe(operation)) {
        Ok(result) => result.unwrap_or(default),
        Err(payload) => {
            set_last_error(VALIDATION, panic_message(&*payload).to_owned());
            std::mem::forget(payload);
            default
        }
    }
}

pub(crate) fn ffi_success(operation: impl FnOnce() -> Option<()>) -> bool {
    ffi(false, || operation().map(|()| true))
}

pub(crate) fn ffi_handle<T>(operation: impl FnOnce() -> Option<T>) -> *mut T {
    ffi(ptr::null_mut(), || {
        operation().map(|handle| Box::into_raw(Box::new(handle)))
    })
}

/// # Safety
/// A non-null handle must be owned, and is released once.
pub(crate) unsafe fn release<T>(handle: *mut T) {
    if !handle.is_null() {
        ffi((), || {
            drop(unsafe { Box::from_raw(handle) });
            Some(())
        });
    }
}

/// # Safety
/// A nonempty span must be readable for the lifetime the caller chooses.
pub(crate) unsafe fn span<'a, T>(data: *const T, count: usize) -> Option<&'a [T]> {
    if count == 0 {
        return Some(&[]);
    }
    if data.is_null() || !data.is_aligned() || count > isize::MAX as usize / size_of::<T>() {
        return reject("invalid memory span");
    }
    Some(unsafe { std::slice::from_raw_parts(data, count) })
}

impl DeviceIdentity {
    /// Resources of another device have IDs of another wgpu instance.
    pub(crate) fn owned<'a, T>(&self, owner: &Self, resource: &'a T) -> Option<&'a T> {
        if self.same_live_device(owner) {
            return Some(resource);
        }
        if self.is_live() {
            return reject("The object belongs to another device.");
        }
        None
    }
}

/// The reason of the last rejected call on this thread, or null when there is
/// none: the device is lost. The text is valid until the next native call.
///
/// # Safety
/// A non-null kind must be writable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn wpe_webgpu_last_error(kind: *mut u32) -> *const c_char {
    LAST_ERROR.with_borrow(|error| {
        let Some((error_kind, message)) = error else {
            return ptr::null();
        };
        if let Some(kind) = unsafe { kind.as_mut() } {
            *kind = *error_kind;
        }
        message.as_ptr()
    })
}

#[cfg(test)]
pub(crate) fn last_error() -> Option<String> {
    LAST_ERROR.with_borrow(|error| {
        let (_, message) = error.as_ref()?;
        Some(message.to_string_lossy().into_owned())
    })
}
